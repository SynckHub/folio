//! Defined terms: their definitions on hover, and the Terms panel.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use fluent_bundle::FluentArgs;
use folio_editor::TermHint;
use folio_format::{Term, TermUse, Terms, terms};
use gpui_kit::{prelude::*, *};
use shell::palette::CommandFamily;

use crate::{
    chrome::button,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    scrollbar::{FocusRow, PanelList},
    workspace::{Panel, Workspace},
};

/// How long typing must rest before the terms are read again.
const REST: Duration = Duration::from_millis(300);
/// Uses a panel shows at first, and adds each time the reader asks for more.
const PAGE: usize = 50;

/// The terms of one open folio.
pub(crate) struct FolioTerms {
    found: Terms,
    members: Vec<Member>,
    /// Waits for typing to rest. The terms are current when there is none.
    refresh: Option<Task<()>>,
}

struct Member {
    file: String,
    name: SharedString,
    /// The offsets are in the editor's text, not in the stored bytes.
    open: bool,
}

#[derive(Default)]
pub(crate) struct TermsPane {
    selected: Option<Selected>,
    scroll: ScrollHandle,
}

#[derive(Clone, PartialEq, Eq)]
struct Selected {
    name: String,
    defined: bool,
    shown: usize,
}

#[derive(Clone, Copy)]
enum Place {
    Definition(usize),
    Use(usize),
}

impl FolioTerms {
    fn term(&self, name: &str) -> Option<&Term> {
        self.found.terms.iter().find(|term| term.name == name)
    }

    /// "1.4" or "line 7".
    fn place(clause: Option<&str>, line: usize) -> SharedString {
        if let Some(clause) = clause {
            return clause.trim_end_matches('.').to_owned().into();
        }
        let mut args = FluentArgs::new();
        args.set("line", line);
        tr_args("term-line", &args)
    }

    /// Where a term is defined and how, as its uses show on hover.
    fn tooltip(&self, term: &Term) -> SharedString {
        let definitions: Vec<_> = term
            .definitions
            .iter()
            .map(|definition| {
                let place = Self::place(definition.clause.as_deref(), definition.line);
                let mut args = FluentArgs::new();
                args.set("document", self.members[definition.document].name.as_ref());
                args.set("place", place.as_ref());
                args.set("clause", definition.clause.is_some().to_string());
                format!("{}\n{}", tr_args("term-place", &args), definition.text)
            })
            .collect();
        definitions.join("\n\n").into()
    }

    fn hints(&self, document: usize) -> Vec<TermHint> {
        let mut hints: Vec<_> = self
            .found
            .terms
            .iter()
            .flat_map(|term| {
                let tooltip = self.tooltip(term);
                term.uses
                    .iter()
                    .filter(move |found| found.document == document)
                    .map(move |found| TermHint {
                        range: found.range.clone(),
                        tooltip: tooltip.clone(),
                    })
            })
            .collect();
        hints.sort_by_key(|hint| hint.range.start);
        hints
    }
}

/// What is wrong with a term, if anything.
pub(crate) fn flag(term: &Term) -> Option<&'static str> {
    if term.definitions.len() > 1 {
        Some(key("term-defined-twice"))
    } else if term.uses.is_empty() {
        Some(key("term-unused"))
    } else {
        None
    }
}

impl Workspace {
    /// Read a folio's terms now when it opens, and after typing rests.
    pub(crate) fn schedule_terms(&mut self, root: &Path, cx: &mut Context<Self>) {
        if !self.terms.contains_key(root) {
            self.refresh_terms(root, cx);
            return;
        }
        let path = root.to_owned();
        let refresh = cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(REST).await;
            let _ = workspace.update(cx, |workspace, cx| workspace.refresh_terms(&path, cx));
        });
        self.terms.get_mut(root).unwrap().refresh = Some(refresh);
    }

    fn refresh_terms(&mut self, root: &Path, cx: &mut Context<Self>) {
        let members = self.members(root, cx);
        let Some(tab) = members.iter().find_map(|member| member.tab) else {
            self.terms.remove(root);
            return;
        };
        let found = {
            let fields = tab.read(cx).field_values(cx);
            terms(members.iter().map(|member| member.syntax), &fields)
        };
        let editors: Vec<_> = members
            .iter()
            .enumerate()
            .filter_map(|(index, member)| Some((index, member.tab?.read(cx).editor.clone())))
            .collect();
        let folio = FolioTerms {
            found,
            members: members
                .iter()
                .map(|member| Member {
                    file: member.entry.file().to_owned(),
                    name: member.entry.name().to_owned().into(),
                    open: member.tab.is_some(),
                })
                .collect(),
            refresh: None,
        };
        for (index, editor) in editors {
            let hints = folio.hints(index);
            editor.update(cx, |editor, cx| editor.set_terms(hints, cx));
        }
        self.terms.insert(root.to_owned(), folio);
        cx.notify();
    }

    /// The active folio, with its terms brought up to date.
    fn current_terms(&mut self, cx: &mut Context<Self>) -> Option<(PathBuf, &FolioTerms)> {
        let root = self.tabs.active()?.read(cx).folio_path()?;
        if self
            .terms
            .get(&root)
            .is_none_or(|terms| terms.refresh.is_some())
        {
            self.refresh_terms(&root, cx);
        }
        let terms = self.terms.get(&root)?;
        Some((root, terms))
    }

    fn show_term(
        &mut self,
        name: &str,
        defined: bool,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, folio)) = self.current_terms(cx) else {
            return;
        };
        let uses = |index: usize| {
            let uses = if defined {
                &folio.term(name)?.uses
            } else {
                let undefined = folio.found.undefined.iter();
                &undefined.clone().find(|phrase| phrase.name == name)?.uses
            };
            uses.get(index)
                .map(|found| (found.document, found.range.clone()))
        };
        let found = match place {
            Place::Use(index) => uses(index),
            Place::Definition(index) => folio
                .term(name)
                .and_then(|term| term.definitions.get(index))
                .map(|definition| (definition.document, definition.range.clone())),
        };
        if let Some((document, range)) = found {
            let member = &folio.members[document];
            let (file, open) = (member.file.clone(), member.open);
            self.show_range(&root, &file, range, open, window, cx);
        }
    }

    /// Go from the term at the caret to its definition. At a definition, list
    /// the uses.
    pub(crate) fn go_to_definition(
        &mut self,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let view = tab.read(cx);
        let file = view.document_file();
        let at = at.unwrap_or_else(|| view.editor.read(cx).selections()[0].head);
        let found = self.current_terms(cx).and_then(|(_, folio)| {
            let document = folio
                .members
                .iter()
                .position(|member| Some(&member.file) == file.as_ref())?;
            let here = |index: usize, range: &std::ops::Range<usize>| {
                index == document && range.start <= at && at <= range.end
            };
            folio.found.terms.iter().find_map(|term| {
                let name = term.name.clone();
                if term
                    .definitions
                    .iter()
                    .any(|definition| here(definition.document, &definition.range))
                {
                    return Some((name, true));
                }
                term.uses
                    .iter()
                    .any(|found| here(found.document, &found.range))
                    .then_some((name, false))
            })
        });
        match found {
            Some((name, true)) => {
                self.terms_pane.selected = Some(Selected {
                    name,
                    defined: true,
                    shown: PAGE,
                });
                self.show_panel(Panel::Terms, window, cx);
            }
            Some((name, false)) => {
                self.show_term(&name, true, Place::Definition(0), window, cx);
            }
            None => self.status = Some(tr("term-none-here")),
        }
        cx.notify();
    }

    pub(crate) fn terms_panel(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let Some(folio) = self
            .tabs
            .active()
            .and_then(|tab| tab.read(cx).folio_path())
            .and_then(|root| self.terms.get(&root))
        else {
            return note(tr("terms-folio-only"), p, cx).into_any_element();
        };
        let mut rows = Rows {
            pane: &self.terms_pane,
            folio,
            list: Vec::new(),
            p,
        };
        if folio.found.terms.is_empty() {
            rows.list
                .push(note(tr("terms-empty"), p, cx).into_any_element());
        }
        for term in &folio.found.terms {
            let first = &term.definitions[0];
            let place = FolioTerms::place(first.clause.as_deref(), first.line);
            if rows.heading(&term.name, true, flag(term), place, term.uses.len(), cx) {
                rows.places(term, cx);
            }
        }
        if !folio.found.undefined.is_empty() {
            rows.list.push(
                div()
                    .px(metrics::S8)
                    .pt(metrics::S16)
                    .pb(metrics::S4)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("terms-undefined"))
                    .into_any_element(),
            );
            for phrase in &folio.found.undefined {
                let place = SharedString::default();
                if rows.heading(&phrase.name, false, None, place, phrase.uses.len(), cx) {
                    rows.uses(&phrase.name, false, &phrase.uses, cx);
                }
            }
        }
        PanelList::new(
            "terms-scroll",
            div()
                .id("terms-list")
                .flex()
                .flex_col()
                .p(metrics::S8)
                .children(rows.list),
        )
        .tracked(&self.terms_pane.scroll)
        .into_any_element()
    }

    /// The panel open at the first used term, with the tooltip of a use.
    #[cfg(debug_assertions)]
    pub(crate) fn stage_terms_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Panel::Terms, window, cx);
        let (_, folio) = self.current_terms(cx).expect("capture folio");
        let terms = folio.found.terms.iter();
        let term = terms
            .clone()
            .find(|term| term.uses.iter().any(|found| found.document == 0))
            .expect("a used term");
        let found = term.uses.iter().find(|found| found.document == 0);
        let (name, range) = (term.name.clone(), found.unwrap().range.clone());
        self.terms_pane.selected = Some(Selected {
            name,
            defined: true,
            shown: PAGE,
        });
        let editor = self.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| editor.feedback_hover_field(range, cx));
    }

    #[cfg(test)]
    pub(crate) fn found_terms(&self, root: &Path) -> &Terms {
        &self.terms[root].found
    }
}

fn note(text: SharedString, p: Palette, cx: &App) -> Div {
    div()
        .px(metrics::S8)
        .py(metrics::S8)
        .text_size(metrics::text_small(cx))
        .text_color(p.muted)
        .child(text)
}

/// The list as it is built: terms, with the places of the selected one.
struct Rows<'a> {
    pane: &'a TermsPane,
    folio: &'a FolioTerms,
    list: Vec<AnyElement>,
    p: Palette,
}

impl Rows<'_> {
    fn push(&mut self, id: String, row: Stateful<Div>) {
        self.list
            .push(FocusRow::new(SharedString::from(id), row, &self.pane.scroll).into_any_element());
    }

    fn row(&self, id: &str) -> Stateful<Div> {
        let p = self.p;
        div()
            .id(SharedString::from(id.to_owned()))
            .role(Role::Button)
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(metrics::S8)
            .cursor_pointer()
            .rounded(metrics::RADIUS)
            .border(metrics::SEPARATOR)
            .border_color(transparent_black())
            .focus_visible(|style| style.border_color(p.accent_ink))
            .px(metrics::S8)
            .py(metrics::S4)
            .hover(move |row| row.bg(p.hover))
    }

    /// A term's own row. Returns whether its places follow.
    fn heading(
        &mut self,
        name: &str,
        defined: bool,
        flag: Option<&'static str>,
        place: SharedString,
        uses: usize,
        cx: &Context<Workspace>,
    ) -> bool {
        let p = self.p;
        let open = self
            .pane
            .selected
            .as_ref()
            .is_some_and(|selected| selected.name == name && selected.defined == defined);
        let caption = |text: SharedString| {
            div()
                .flex_shrink_0()
                .text_size(metrics::text_caption(cx))
                .text_color(p.muted)
                .child(text)
        };
        let id = format!("term-{defined}-{name}");
        let selected = Selected {
            name: name.to_owned(),
            defined,
            shown: PAGE,
        };
        let row = self
            .row(&id)
            .aria_expanded(open)
            .when(open, |row| {
                row.bg(p.selection).font_weight(FontWeight::SEMIBOLD)
            })
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .child(SharedString::from(name.to_owned())),
            )
            .children(flag.map(|flag| {
                let text = tr(flag);
                caption(text.clone()).text_color(CommandFamily::Orange.color(p))
            }))
            .child(caption(place))
            .child(
                caption(uses.to_string().into())
                    .min_w(metrics::S16)
                    .text_right(),
            )
            .on_click(cx.listener(move |workspace, _, _, cx| {
                workspace.terms_pane.selected = (!open).then(|| selected.clone());
                cx.notify();
            }));
        self.push(id, row);
        open
    }

    fn places(&mut self, term: &Term, cx: &Context<Workspace>) {
        for (index, definition) in term.definitions.iter().enumerate() {
            let place = FolioTerms::place(definition.clause.as_deref(), definition.line);
            self.place(
                &term.name,
                true,
                Place::Definition(index),
                place,
                definition.text.clone().into_any_element(),
                cx,
            );
        }
        self.uses(&term.name, true, &term.uses, cx);
    }

    fn uses(&mut self, name: &str, defined: bool, uses: &[TermUse], cx: &Context<Workspace>) {
        let shown = self
            .pane
            .selected
            .as_ref()
            .map_or(PAGE, |selected| selected.shown);
        let mut document = None;
        for (index, found) in uses.iter().take(shown).enumerate() {
            if self.folio.members.len() > 1 && document != Some(found.document) {
                document = Some(found.document);
                self.list.push(
                    div()
                        .flex_shrink_0()
                        .pl(metrics::S16)
                        .pt(metrics::S8)
                        .text_size(metrics::text_caption(cx))
                        .text_color(self.p.muted)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(self.folio.members[found.document].name.clone())
                        .into_any_element(),
                );
            }
            let excerpt = StyledText::new(found.excerpt.clone()).with_highlights([(
                found.highlight.clone(),
                HighlightStyle {
                    background_color: Some(self.p.selection),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )]);
            self.place(
                name,
                defined,
                Place::Use(index),
                FolioTerms::place(found.clause.as_deref(), found.line),
                excerpt.into_any_element(),
                cx,
            );
        }
        if uses.len() > shown {
            let mut args = FluentArgs::new();
            args.set("count", uses.len() - shown);
            self.list.push(
                button("terms-more", self.p, cx)
                    .label(tr_args("terms-more", &args))
                    .on_click(cx.listener(|workspace, _, _, cx| {
                        if let Some(selected) = &mut workspace.terms_pane.selected {
                            selected.shown += PAGE;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
    }

    fn place(
        &mut self,
        name: &str,
        defined: bool,
        place: Place,
        location: SharedString,
        text: AnyElement,
        cx: &Context<Workspace>,
    ) {
        let id = match place {
            Place::Definition(index) => format!("term-definition-{index}"),
            Place::Use(index) => format!("term-use-{index}"),
        };
        let name = name.to_owned();
        let row = self
            .row(&id)
            .ml(metrics::S8)
            .items_start()
            .child(
                div()
                    .w(metrics::TERM_PLACE_WIDTH)
                    .flex_shrink_0()
                    .text_size(metrics::text_small(cx))
                    .text_color(self.p.muted)
                    .child(location),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .when(matches!(place, Place::Use(_)), |text| text.truncate())
                    .text_size(metrics::text_small(cx))
                    .child(text),
            )
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.show_term(&name, defined, place, window, cx);
            }));
        self.push(id, row);
    }
}
