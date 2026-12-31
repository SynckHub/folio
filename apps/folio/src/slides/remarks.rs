//! Comments on slides. They are those of documents, kept with the lines of what they are about.

use std::ops::Range;

use folio_package::CommentAnchor;
use gpui_kit::{prelude::*, *};
use slide_format::Id;

use super::{Reveal, Slides, stage::Sheet};
use crate::{
    chrome::icon, document_view::DocumentView, l10n::tr, metrics, palette::Palette,
    ui_assets::regular,
};

/// How large the sign beside something with a comment is.
const SIGN: f32 = 20.;

/// Somebody pressed the sign of a comment.
pub(crate) struct ShowRemark;
impl EventEmitter<ShowRemark> for DocumentView {}

/// Where the comments are in the text of the slides, and what was chosen when one of them
/// was last shown.
#[derive(Default)]
pub(super) struct Remarks {
    places: Vec<(String, Range<usize>)>,
    shown_for: Option<(usize, Vec<Id>)>,
}

impl Slides {
    /// The slide and the thing on it that this place in the text belongs to.
    pub(super) fn thing_at(&self, text: &str, at: usize) -> Option<(usize, Option<Id>)> {
        let spans = self.deck.slide_spans();
        let index = spans.iter().rposition(|span| span.start <= at)?;
        let line = text.get(..at)?.matches('\n').count() + 1;
        let things = self.deck.slide(index)?.root.all().into_iter().skip(1);
        let found = things
            .filter(|thing| thing.line().is_some_and(|first| first <= line))
            .max_by_key(|thing| thing.line());
        Some((index, found.map(|thing| thing.id)))
    }

    /// What a new comment is about: what is chosen, or the slide.
    fn remarked(&self, text: &str) -> Option<Range<usize>> {
        let thing = self.chosen_thing().and_then(|thing| thing.span());
        let lines = match thing {
            Some(lines) => lines,
            None => {
                let start = self.deck.slide_spans().get(self.slide)?.start;
                let line = text.get(..start)?.matches('\n').count() + 1;
                line..line + 1
            }
        };
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        let start = *starts.get(lines.start - 1)?;
        let end = starts.get(lines.end - 1).copied().unwrap_or(text.len());
        let start = start + text[start..end].len() - text[start..end].trim_start().len();
        Some(start..start + text[start..end].trim_end().len())
    }
}

/// Where the comments are after a change that moved what they are about to another place, which
/// the text says as something that went away and something that came.
fn moved(
    places: &[(String, Range<usize>)],
    now: &[(String, Range<usize>)],
    was: &str,
    text: &str,
) -> Vec<(String, Range<usize>)> {
    let moved = places.iter().filter_map(|(id, range)| {
        let quote = was.get(range.clone())?;
        let stays = now.iter().find(|(other, _)| other == id);
        if stays.is_some_and(|(_, range)| text.get(range.clone()) == Some(quote)) {
            return None;
        }
        // When there are fewer of it, it was changed, and another that says the same stayed.
        if quote.is_empty() || text.matches(quote).count() < was.matches(quote).count() {
            return None;
        }
        let range = CommentAnchor::at(was, range.clone())?.resolve(text)?;
        Some((id.clone(), range))
    });
    moved.collect()
}

impl DocumentView {
    fn remark_places(&self, cx: &App) -> Vec<(String, Range<usize>)> {
        let editor = self.editor.read(cx);
        let places = editor.comment_ranges();
        places.map(|(id, range)| (id.to_owned(), range)).collect()
    }

    /// The comments stay with what they are about after the text of the slides changed.
    pub(super) fn move_remarks(&mut self, was: &str, text: &str, cx: &mut Context<Self>) {
        let now = self.remark_places(cx);
        let Some(slides) = &self.slides else {
            return;
        };
        for (id, range) in moved(&slides.remarks.places, &now, was, text) {
            self.editor
                .update(cx, |editor, cx| editor.move_comment(&id, range, cx));
        }
        self.note_remarks(cx);
    }

    pub(crate) fn note_remarks(&mut self, cx: &App) {
        let places = self.remark_places(cx);
        if let Some(slides) = &mut self.slides {
            slides.remarks.places = places;
        }
    }

    /// The comments that are there now, and the one on what is chosen.
    pub(super) fn follow_remarks(&mut self, cx: &mut Context<Self>) {
        self.note_remarks(cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let chosen = (slides.slide, slides.chosen.clone());
        if slides.remarks.shown_for.as_ref() == Some(&chosen) {
            return;
        }
        slides.remarks.shown_for = Some(chosen);
        let Some(slides) = &self.slides else {
            return;
        };
        let text = slides.deck.text();
        let is_chosen = |range: &Range<usize>| {
            let at = slides.thing_at(&text, range.start);
            at.is_some_and(|(slide, id)| {
                slide == slides.slide && id.is_some_and(|id| slides.chosen.contains(&id))
            })
        };
        let of_chosen = slides.remarks.places.iter();
        let of_chosen: Vec<_> = of_chosen.filter(|(_, range)| is_chosen(range)).collect();
        let open = |id: &&(String, Range<usize>)| self.is_open_comment(&id.0);
        let found = of_chosen.iter().copied().find(open);
        let found = found.or(of_chosen.first().copied());
        let found = found.map(|(id, _)| id.clone());
        self.activate_comment(found, cx);
    }

    /// The lines that a new comment is about.
    pub(crate) fn remarked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Range<usize> {
        self.finish_writing(window, cx);
        let text = self.editor.read(cx).snapshot().text();
        let range = self
            .slides
            .as_ref()
            .and_then(|slides| slides.remarked(&text));
        range.unwrap_or_default()
    }

    /// The words of what a comment is about, or the title of its slide.
    pub(crate) fn remarked_words(&self, at: usize, cx: &App) -> SharedString {
        let Some(slides) = &self.slides else {
            return SharedString::default();
        };
        let Some((index, id)) = slides.thing_at(&slides.deck.text(), at) else {
            return SharedString::default();
        };
        let thing = id.and_then(|id| slides.deck.slide(index)?.thing(id));
        let fields = self.field_values(cx);
        let words = thing.map(|thing| super::words(thing, &fields));
        match words.filter(|words| !words.trim().is_empty()) {
            Some(words) => words.into(),
            None => self.slide_name(index, cx),
        }
    }

    /// The number and the title of a slide.
    pub(crate) fn slide_name(&self, index: usize, cx: &App) -> SharedString {
        let number = self.slides.as_ref().map(|slides| slides.number_of(index));
        let title = self.slide_titles(cx).into_iter().nth(index);
        let title = title.map(|title| title.label).unwrap_or_default();
        format!("{} · {title}", number.unwrap_or_default()).into()
    }

    /// The slide that this place in the text belongs to.
    pub(crate) fn slide_of(&self, at: usize) -> Option<usize> {
        let slides = self.slides.as_ref()?;
        let spans = slides.deck.slide_spans();
        spans.iter().rposition(|span| span.start <= at)
    }

    /// Shows and chooses what a comment is about.
    pub(crate) fn go_to_thing_at(
        &mut self,
        at: usize,
        takes_keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let Some((slide, id)) = slides.thing_at(&slides.deck.text(), at) else {
            return;
        };
        if slides.is_all() {
            self.go_into_slide(slide, window, cx);
        }
        self.turn_to(slide, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.surface.reveal = Some(Reveal::Middle);
            slides.choose(id);
            slides.remarks.shown_for = Some((slide, slides.chosen.clone()));
            if takes_keys {
                slides.focus.clone().focus(window, cx);
            }
        }
        cx.notify();
    }

    /// A sign beside each thing with a comment that is not resolved.
    pub(super) fn render_remarks(&self, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(slides) = &self.slides else {
            return Vec::new();
        };
        let text = slides.deck.text();
        let view = slides.in_view();
        let mut signs: Vec<(usize, Option<Id>, String, bool)> = Vec::new();
        for (id, range) in &slides.remarks.places {
            let Some((slide, thing)) = slides.thing_at(&text, range.start) else {
                continue;
            };
            let has_one = signs
                .iter()
                .any(|(other, of, _, _)| (*other, *of) == (slide, thing));
            if has_one || !view.contains(&slide) || !self.is_open_comment(id) {
                continue;
            }
            let is_active = self.active_comment() == Some(id);
            signs.push((slide, thing, id.clone(), is_active));
        }
        let signs = signs
            .into_iter()
            .filter_map(|(slide, thing, id, is_active)| {
                let sheet: Sheet = slides.sheet(slide);
                let corner = match thing {
                    Some(thing) if !slides.is_out_of_sight(slide, thing) => {
                        let placed = slides.scene_of(slide)?.placed(thing)?;
                        sheet.on_screen(placed.rect).top_right()
                    }
                    _ => sheet.page.top_right(),
                };
                let at = corner - point(px(SIGN / 2.), px(SIGN / 2.)) - sheet.room.origin;
                let ink = if is_active { p.paper } else { p.accent };
                let element = ElementId::from(SharedString::from(format!("slide-comment-{id}")));
                let sign = div()
                    .id(element)
                    .role(Role::Button)
                    .aria_label(tr("comments"))
                    .test_support()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .size(px(SIGN))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(metrics::RADIUS)
                    .border(metrics::SEPARATOR)
                    .border_color(p.accent)
                    .bg(if is_active { p.accent } else { p.panel })
                    .cursor_pointer()
                    .child(icon(regular::COMMENT, metrics::SMALL_ICON, ink))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_comment(id.clone(), true, window, cx);
                        cx.emit(ShowRemark);
                    }));
                Some(sign.into_any_element())
            });
        signs.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn a_comment_goes_with_what_it_is_about() {
        let was = "::: slide\n[text]\n  One\n[text]\n  Two\n:::\n";
        let text = "::: slide\n[text]\n  Two\n[text]\n  One\n:::\n";
        let at = was.find("[text]\n  One").unwrap();
        let places = vec![("a".to_owned(), at..at + "[text]\n  One".len())];
        let there = text.find("[text]\n  One").unwrap();
        let found = moved(&places, &[], was, text);
        assert_eq!(found, [("a".to_owned(), there..there + 12)]);

        // A copy that says the same does not get the comment of what was changed.
        let was = "::: slide\n[text]\n  One\n[text]\n  One\n:::\n";
        let text = "::: slide\n[text]\n  New\n[text]\n  One\n:::\n";
        let now = [("a".to_owned(), at..at + 12)];
        assert!(moved(&places, &now, was, text).is_empty());
    }
}
