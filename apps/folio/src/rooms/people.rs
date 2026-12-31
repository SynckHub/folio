//! Who else is in the folio, and where.

use std::{collections::BTreeMap, path::Path};

use fluent_bundle::FluentArgs;
use folio_editor::{Reader, Selection};
use folio_room::{At, Person, Place, Site};
use gpui_kit::{prelude::*, *};

use crate::{
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    slides::Other,
    workspace::Workspace,
};

/// So many have a sign of their own. The others are a number.
const SHOWN: usize = 5;
const SIGN: Pixels = metrics::S24;
/// Colours that are far from each other and that white letters can be read on, also for people
/// who see fewer colours.
const COLORS: [u32; 8] = [
    0x1a73c7, 0xc2410c, 0x15803d, 0x9333ea, 0xbe185d, 0x0f766e, 0xa16207, 0x4f46e5,
];

/// The colour of everybody who is here, in all that shows them.
#[derive(Clone, Default)]
pub(super) struct Colors(BTreeMap<Site, usize>);

impl Colors {
    /// Who was here keeps the colour, and nobody new gets one that is taken while others are free.
    fn follow(&mut self, people: &[Person]) {
        self.0
            .retain(|site, _| people.iter().any(|one| one.site == *site));
        for person in people {
            if self.0.contains_key(&person.site) {
                continue;
            }
            let first = person.site as usize % COLORS.len();
            let mut others = (0..COLORS.len()).map(|step| (first + step) % COLORS.len());
            let free = others.find(|color| !self.0.values().any(|taken| taken == color));
            self.0.insert(person.site, free.unwrap_or(first));
        }
    }

    pub(super) fn of(&self, site: Site) -> Hsla {
        let color = self.0.get(&site).copied().unwrap_or_default();
        rgb(COLORS[color]).into()
    }
}

/// "AB" for Ana Belén, and for ana.belen@example.com.
fn initials(name: &str) -> SharedString {
    let address = name.split_once('@').filter(|_| !name.contains(' '));
    let name = address.map_or(name.to_owned(), |(own, _)| {
        own.replace(['.', '_', '-'], " ")
    });
    // What is in brackets, such as `(guest)`, is no name.
    let words = name.split_whitespace();
    let words: Vec<_> = words.filter(|word| !word.starts_with('(')).collect();
    let first = words.first().and_then(|word| word.chars().next());
    let last = words.last().filter(|_| words.len() > 1);
    let last = last.and_then(|word| word.chars().next());
    let letters: String = first.into_iter().chain(last).collect();
    match letters.is_empty() {
        true => "?".into(),
        false => letters.to_uppercase().into(),
    }
}

impl Workspace {
    /// Says to the others where this person is.
    pub(super) fn say_place(&mut self, root: &Path, cx: &mut Context<Self>) {
        let place = self.place_in(root, cx);
        if let Some(room) = self.room_mut(root) {
            room.session.go_to(place);
        }
    }

    fn place_in(&self, root: &Path, cx: &App) -> Option<Place> {
        if let Some(book) = self.active_book() {
            return (book.root() == root).then(|| self.place_in_sheets(book, cx))?;
        }
        let view = self.tabs.active()?.read(cx);
        if view.folio_path().as_deref() != Some(root) {
            return None;
        }
        let part = view.folio_document_id.clone()?;
        let at = if self.tabs.showing_auxiliary() {
            None
        } else if let Some((slide, things)) = view.place_on_slides() {
            Some(At::Slide { slide, things })
        } else {
            let selections = view.editor.read(cx).selections().into_iter();
            let places = selections.map(|place| (place.anchor, place.head));
            Some(At::Text(places.collect()))
        };
        Some(Place { part, at })
    }

    /// Shows the others where they are.
    pub(super) fn show_people(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(room) = self.room_mut(root) else {
            return;
        };
        let mut people = room.session.people();
        for person in people.iter_mut().filter(|one| one.name.is_empty()) {
            person.name = tr("room-no-name").into();
        }
        let is_new = room.people != people;
        room.people.clone_from(&people);
        room.colors.follow(&people);
        let colors = room.colors.clone();
        for tab in self.documents_of(root, cx) {
            let view = tab.read(cx);
            let (id, is_slides) = (view.folio_document_id.clone(), view.is_slides());
            let here = people.iter().filter_map(|person| {
                let place = person.place.as_ref()?;
                (Some(&place.part) == id.as_ref()).then_some((person, place.at.as_ref()?))
            });
            if is_slides {
                let others = here.filter_map(|(person, at)| match at {
                    At::Slide { slide, things } => Some(Other {
                        name: person.name.clone().into(),
                        color: colors.of(person.site),
                        slide: *slide,
                        things: things.clone(),
                    }),
                    _ => None,
                });
                let others = others.collect();
                tab.update(cx, |view, cx| view.set_others(others, cx));
            } else {
                let readers = here.filter_map(|(person, at)| match at {
                    At::Text(places) => Some(Reader {
                        id: person.site.into(),
                        name: person.name.clone().into(),
                        color: colors.of(person.site),
                        selections: places
                            .iter()
                            .map(|&(anchor, head)| Selection { anchor, head })
                            .collect(),
                    }),
                    _ => None,
                });
                let readers = readers.collect();
                let editor = view.editor.clone();
                editor.update(cx, |editor, cx| editor.set_readers(readers, cx));
            }
        }
        self.show_people_in_sheets(root, &people, &colors, cx);
        if is_new {
            cx.notify();
        }
    }

    /// Goes to where somebody else is.
    fn go_to_person(
        &mut self,
        root: &Path,
        site: Site,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = self.room(root) else {
            return;
        };
        let person = room.people.iter().find(|person| person.site == site);
        let Some(place) = person.and_then(|person| person.place.clone()) else {
            return;
        };
        let parts = room.session.state().map(|state| state.parts());
        let part =
            parts.and_then(|parts| parts.iter().find(|part| part.id() == place.part).cloned());
        let Some(part) = part else {
            return;
        };
        if !self.show_part(root, part.file(), window, cx) {
            return;
        }
        match place.at {
            Some(At::Text(places)) => {
                let Some(tab) = self.tabs.active().cloned() else {
                    return;
                };
                let editor = tab.read(cx).editor.clone();
                let Some(&(_, at)) = places.last() else {
                    return;
                };
                editor.update(cx, |editor, cx| {
                    if at <= editor.snapshot().len() {
                        editor.jump_to(Selection::caret(at), window, cx);
                    }
                });
            }
            Some(At::Slide { slide, .. }) => {
                if let Some(tab) = self.tabs.active().cloned() {
                    tab.update(cx, |view, cx| view.go_to_other(slide, window, cx));
                }
            }
            Some(At::Cells { section, cells }) => {
                self.go_to_person_in_sheets(&section, &cells, window, cx);
            }
            None => {}
        }
    }

    /// The signs of the others in the folio in front. A click goes to where one is.
    pub(crate) fn render_people(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let room = self.room_in_front(cx)?;
        let root = room.root.clone()?;
        let people = &room.people;
        if people.is_empty() {
            return None;
        }
        let sign = |id: ElementId, name: SharedString, letters: SharedString, color: Hsla| {
            div()
                .id(id)
                .role(gpui_kit::Role::Button)
                .aria_label(name)
                .test_support()
                .size(SIGN)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(metrics::RADIUS_FULL)
                .border(metrics::SEPARATOR)
                .border_color(p.panel)
                .bg(color)
                .text_color(white())
                .text_size(metrics::SIGN_TEXT)
                .font_weight(FontWeight::SEMIBOLD)
                .child(letters)
        };
        let shown = people.iter().take(SHOWN).map(|person| {
            let (root, site) = (root.clone(), person.site);
            let name = self.person_label(room, person);
            let email = person.email.clone().filter(|email| *email != person.name);
            let tip: SharedString = match email {
                Some(email) => format!("{name}\n{email}").into(),
                None => name.clone(),
            };
            sign(
                ("person", site as usize).into(),
                name,
                initials(&person.name),
                room.colors.of(site),
            )
            .cursor_pointer()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.go_to_person(&root, site, window, cx);
            }))
            .into_any_element()
        });
        let mut shown: Vec<_> = shown.collect();
        if people.len() > SHOWN {
            let names: Vec<_> = people[SHOWN..]
                .iter()
                .map(|one| one.name.as_str())
                .collect();
            let names: SharedString = names.join(", ").into();
            let more = format!("+{}", people.len() - SHOWN);
            let tip = names.clone();
            let more = sign("more-people".into(), names, more.into(), p.muted).tooltip(
                move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                },
            );
            shown.push(more.into_any_element());
        }
        let row = div()
            .id("people")
            .role(gpui_kit::Role::Group)
            .aria_label(tr("room-people"))
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::S2)
            .mr(metrics::S4)
            .children(shown);
        Some(row.into_any_element())
    }

    /// "Ana Belén · Contract".
    fn person_label(&self, room: &super::OpenRoom, person: &Person) -> SharedString {
        let parts = room.session.state().map(|state| state.parts());
        let part = person.place.as_ref().and_then(|place| {
            let parts = parts.as_ref()?.iter();
            let mut parts = parts.filter(|part| part.id() == place.part);
            Some(parts.next()?.name().to_owned())
        });
        match part {
            Some(part) => {
                let mut args = FluentArgs::new();
                args.set("name", person.name.as_str());
                args.set("part", part);
                tr_args("room-person", &args)
            }
            None => person.name.clone().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use folio_room::{Person, Role};

    use super::{Colors, initials};

    #[test]
    fn names_are_short_signs() {
        for (name, sign) in [
            ("Ana Belén Ruiz", "AR"),
            ("eva", "E"),
            ("Sam Webb (guest)", "SW"),
            ("Sam (guest)", "S"),
            ("", "?"),
            ("Øystein Ås", "ØÅ"),
            ("ana.ruiz@example.com", "AR"),
            ("eva@example.com", "E"),
        ] {
            assert_eq!(initials(name), sign);
        }
    }

    #[test]
    fn nobody_shares_a_colour_while_there_are_others() {
        let person = |site| Person {
            site,
            account: String::new(),
            name: String::new(),
            email: None,
            role: Role::Edit,
            place: None,
        };
        let mut colors = Colors::default();
        colors.follow(&[person(9)]);
        let nine = colors.of(9);
        // The first one comes back, and would have the same.
        colors.follow(&[person(1), person(9)]);
        assert_eq!(colors.of(9), nine);
        assert_ne!(colors.of(1), nine);
        let all: Vec<_> = (1..=9).map(person).collect();
        colors.follow(&all[..8]);
        let used: BTreeSet<_> = colors.0.values().collect();
        assert_eq!(used.len(), 8);
        colors.follow(&all);
        assert_eq!(colors.0.len(), 9);
    }
}
