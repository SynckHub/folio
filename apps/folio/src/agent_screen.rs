//! What an assistant can do with the screen: see what is on it, show a place or
//! a panel, and change how it looks. Its tools run in a program of their own, so
//! each call is a question to the window, by a file in the folder of the copy.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use folio_editor::Selection;
use folio_format::{Length, lines_with};
use folio_package::{Folio, PartKind};
use gpui_kit::{prelude::*, *};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shell::panels::arrangement::MovablePanel as _;

use crate::{
    agent_tools::Contents,
    commands::Command,
    documents::{DocumentView, Mode},
    preferences::{DocumentFont, Measured, PageMargins, ReadingWidth, Settings},
    tabs::TabId,
    workspace::{Panel, Workspace},
};

pub const GUIDE: &str = include_str!("agent_screen.txt");

const QUESTION: &str = "question.json";
/// How often the window looks for a question while the assistant works.
const LOOK: Duration = Duration::from_millis(100);
/// How long a tool waits for the window, so that a call always ends.
const PATIENCE: Duration = Duration::from_secs(10);
/// The most of a line that is told.
const EXCERPT: usize = 160;

type Result<T, E = String> = std::result::Result<T, E>;

#[derive(Deserialize, Serialize)]
pub struct Question {
    id: String,
    pub tool: String,
    pub arguments: Value,
}

pub fn is_tool(name: &str) -> bool {
    matches!(name, "look" | "open" | "adjust")
}

pub fn definitions() -> Vec<Value> {
    let text = |about: &str| json!({"type": "string", "description": about});
    let panels: Vec<_> = panels().map(name_of).collect();
    let fonts = format!(
        "Of documents: {}. In plain text only {}.",
        font_names(DocumentFont::ALL),
        font_names(DocumentFont::MONOSPACE)
    );
    let tool = |name: &str, about: &str, properties: Value| {
        json!({
            "name": name,
            "description": about,
            "inputSchema": {"type": "object", "properties": properties, "required": []},
        })
    };
    vec![
        tool(
            "look",
            "What the person has on the screen now: the part in front and where they are in it, the panels, and the size of the text.",
            json!({}),
        ),
        tool(
            "open",
            "Show the person a place or a panel. `name` is the part to bring to the front, and `text`, `slide` or `cells` the place in it.",
            json!({
                "name": text("A document, sheet or presentation. Without it, the one in front."),
                "text": text("Words of one line of a document or a presentation, as \"read\" shows them. It goes to the first line that has them, or to your open suggestion with them."),
                "slide": {"type": "integer", "description": "The place of a slide in the presentation, hidden ones too. The first is 1."},
                "cells": text("Cells as the other tools write them, such as Terms!B2 or Payments[Total]."),
                "panel": {"type": "string", "enum": panels},
                "close": {"type": "boolean", "description": "Close the panel instead."},
            }),
        ),
        tool(
            "adjust",
            "Change how things look on the person's screen, never on paper. Give only what changes.",
            json!({
                "text_size": text("Points from 6 to 72, or \"output\" for the printed size. Of documents."),
                "font": text(&fonts),
                "line_spacing": text("From 0.8 to 3, or \"output\" for the printed one. Of documents."),
                "width": text("Of the text: \"output\", \"narrow\", \"standard\", \"wide\", \"window\", or a length such as \"16 cm\". Of documents."),
                "margins": text("At the sides of the text: \"output\", \"narrow\", \"standard\", \"wide\", or a length up to 8 cm. Of documents."),
                "zoom": {"type": "integer", "description": "Percent, from 50 to 200."},
                "view": {"type": "string", "enum": ["rich text", "plain text"]},
                "output": {"type": "string", "enum": ["open", "closed"], "description": "The printed pages beside the part."},
            }),
        ),
    ]
}

/// Asks the window, from the program of the tools, and waits for what it says.
pub fn ask(folder: &Path, tool: &str, arguments: &Value) -> Result<String> {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let number = ASKED.fetch_add(1, Ordering::Relaxed);
    let question = Question {
        id: format!("{}-{number}", process::id()),
        tool: tool.to_owned(),
        arguments: arguments.clone(),
    };
    let answer = answer_file(folder, &question);
    put(&folder.join(QUESTION), &json!(question)).map_err(|error| error.to_string())?;
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if let Ok(text) = fs::read(&answer) {
            let _ = fs::remove_file(&answer);
            return serde_json::from_slice::<Result<String>>(&text)
                .map_err(|error| error.to_string())?;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_file(folder.join(QUESTION));
    Err("The window did not answer. Go on without it.".to_owned())
}

/// What the tools ask, if they do now.
pub fn question(folder: &Path) -> Option<Question> {
    let path = folder.join(QUESTION);
    let text = fs::read(&path).ok()?;
    let _ = fs::remove_file(&path);
    serde_json::from_slice(&text).ok()
}

/// The next question of the tools.
pub async fn next_question(folder: &Path, executor: &BackgroundExecutor) -> Question {
    loop {
        if let Some(question) = question(folder) {
            return question;
        }
        executor.timer(LOOK).await;
    }
}

pub fn answer(folder: &Path, question: &Question, said: &Result<String>) -> io::Result<()> {
    put(&answer_file(folder, question), &json!(said))
}

fn answer_file(folder: &Path, question: &Question) -> PathBuf {
    folder.join(format!("answer-{}.json", question.id))
}

/// Whoever reads the file finds all of it.
fn put(path: &Path, value: &Value) -> io::Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, value.to_string())?;
    fs::rename(new, path)
}

/// One of the folios that the conversation is about.
pub(crate) struct Known<'a> {
    pub root: Option<PathBuf>,
    pub contents: &'a Contents,
    /// The tab of a document that is in no folio.
    pub alone: Option<EntityId>,
}

/// The panels that can be opened and closed. The conversation is not one of them.
fn panels() -> impl Iterator<Item = Panel> {
    Panel::LEFT.iter().chain(Panel::RIGHT).copied()
}

fn name_of(panel: Panel) -> &'static str {
    panel.name().trim_start_matches("panel-")
}

/// What is given for a name. Models write numbers as text too, and leave some empty.
fn given(arguments: &Value, name: &str) -> Option<String> {
    let text = match &arguments[name] {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn number_in<T: std::str::FromStr + PartialOrd + std::fmt::Display>(
    text: &str,
    range: &std::ops::RangeInclusive<T>,
    what: &str,
) -> Result<T> {
    let number = text.trim_end_matches("pt").trim_end_matches('%').trim_end();
    let number = number.replace(',', ".").parse().ok();
    number
        .filter(|number| range.contains(number))
        .ok_or_else(|| {
            format!(
                "{what} is a number from {} to {}. Nothing was changed.",
                range.start(),
                range.end()
            )
        })
}

/// Where words are in a text: the words themselves, or the line that shows them. And how many
/// lines have them.
fn find_words(text: &str, words: &str) -> Option<(Selection, usize)> {
    let mut lines = lines_with(text, words);
    let (_, line) = lines.next()?;
    let start = line.as_ptr() as usize - text.as_ptr() as usize;
    let range = match line.find(words) {
        Some(at) => start + at..start + at + words.len(),
        None => start..start + line.len(),
    };
    let selection = Selection {
        anchor: range.start,
        head: range.end,
    };
    Some((selection, 1 + lines.count()))
}

fn excerpt(line: &str) -> String {
    match line.char_indices().nth(EXCERPT) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn font_name(font: DocumentFont) -> String {
    match font {
        DocumentFont::Page => "output".to_owned(),
        font => font.label().to_string(),
    }
}

fn font_names(fonts: &[DocumentFont]) -> String {
    let names: Vec<_> = fonts.iter().copied().map(font_name).collect();
    names.join(", ")
}

/// Where a suggestion that nobody accepted or rejected has these words.
fn find_suggestion(view: &DocumentView, words: &str, cx: &App) -> Option<Selection> {
    let editor = view.editor.read(cx);
    let mut pending = view.suggestions.pending();
    pending.find_map(|(_, item)| {
        lines_with(&item.after, words).next()?;
        let range = item.resolve(editor)?;
        Some(Selection {
            anchor: range.start,
            head: range.end,
        })
    })
}

fn or_output(value: Option<f64>, unit: &str) -> String {
    value.map_or("as in the output".into(), |value| format!("{value}{unit}"))
}

impl Workspace {
    /// Does what a tool asks of the window, and says what is on the screen then.
    pub(crate) fn answer_on_screen(
        &mut self,
        question: &Question,
        known: &[Known],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String> {
        let arguments = &question.arguments;
        if question.tool != "look" && self.overlay.is_some() {
            return Err(
                "The person has a dialog or the settings open. Ask them to close it.".into(),
            );
        }
        let said = match question.tool.as_str() {
            "open" => self.open_for_agent(arguments, known, window, cx)?,
            "adjust" => {
                self.adjust_for_agent(arguments, window, cx)?;
                String::new()
            }
            _ => String::new(),
        };
        self.see_room(window, cx);
        Ok(said + &self.on_screen(known, cx))
    }

    /// Nobody writes elsewhere than to the assistant, so another place can come to the front.
    fn may_move(&self, window: &Window, cx: &App) -> Result<()> {
        let agent = self.panel_focus(Panel::Agent, cx);
        match window.focused(cx).is_none() || agent.contains_focused(window, cx) {
            true => Ok(()),
            false => Err("The person is working in the window, so what is in front stays. Tell them where to look instead.".into()),
        }
    }

    fn open_for_agent(
        &mut self,
        arguments: &Value,
        known: &[Known],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String> {
        let [folio, name, words, cells] =
            ["folio", "name", "text", "cells"].map(|key| given(arguments, key));
        let slide = given(arguments, "slide")
            .map(|slide| slide.parse::<usize>())
            .transpose()
            .map_err(|_| "slide is a whole number.")?
            // Some models give every property, and 0 is no slide.
            .filter(|slide| *slide > 0);
        let panel = given(arguments, "panel")
            .map(|wanted| {
                panels()
                    .find(|panel| name_of(*panel) == wanted)
                    .ok_or_else(|| format!("There is no panel {wanted}."))
            })
            .transpose()?;
        let is_place = name.is_some() || words.is_some() || cells.is_some() || slide.is_some();
        if !is_place && panel.is_none() {
            return Err("Give a name, a place or a panel.".into());
        }
        let mut said = String::new();
        if is_place {
            let known = match &folio {
                None => known.first(),
                Some(name) => known
                    .iter()
                    .find(|one| one.contents.name.to_lowercase() == name.to_lowercase()),
            };
            let known = known.ok_or("There is no folio with that name.")?;
            self.may_move(window, cx)?;
            let focused = window.focused(cx);
            let went = match cells {
                Some(cells) => self.go_to_cells_of(known, &cells, window, cx),
                None => {
                    self.go_to_text_of(known, name.as_deref(), words.as_deref(), slide, window, cx)
                }
            };
            // They go on writing to the assistant.
            if let Some(focused) = focused {
                focused.focus(window, cx);
            }
            said = went?;
        }
        if let Some(panel) = panel {
            let is_open = arguments["close"] != true;
            self.show_panel_for_agent(panel, is_open, window, cx)?;
        }
        Ok(said)
    }

    fn go_to_cells_of(
        &mut self,
        known: &Known,
        cells: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String> {
        let root = known.root.as_deref();
        let root = root.filter(|_| !known.contents.sheets.is_empty());
        let root = root.ok_or("There are no sheets.")?;
        let id = self
            .open_book(root, window, cx)
            .map_err(|error| error.to_string())?;
        let view = self.book(id).expect("an open book").view.clone();
        let went = match view.read(cx).is_typing() {
            true => Err("The person is writing in a cell.".to_owned()),
            false => sheet_tools::cells_named(&view.read(cx).book, cells),
        };
        let went = went.map(|(section, cells)| {
            self.go_to_cells(id, section, cells, window, cx);
            String::new()
        });
        self.forget_unshown_book(id, window, cx);
        went
    }

    fn go_to_text_of(
        &mut self,
        known: &Known,
        name: Option<&str>,
        words: Option<&str>,
        slide: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String> {
        if let Some(name) = name {
            let file = self.file_named(known, name, cx);
            let is_shown = match (known.root.as_deref(), file, known.alone) {
                (Some(root), Some(file), _) => self.show_part(root, &file, window, cx),
                (None, Some(_), Some(tab)) => {
                    self.activate(tab, window, cx);
                    true
                }
                _ => return Err(format!("There is no part named {name}.")),
            };
            if !is_shown {
                return Err(format!("“{name}” could not be opened."));
            }
        }
        if words.is_none() && slide.is_none() {
            return Ok(String::new());
        }
        let tab = self.document_tab().cloned();
        let tab = tab.filter(|tab| {
            let view = tab.read(cx);
            is_of(view, tab.entity_id(), known) && !self.tabs.is_unavailable(tab.entity_id())
        });
        let tab = tab.ok_or(
            "What is in front is no document or presentation of this folio. Give its `name`.",
        )?;
        let view = tab.read(cx);
        if let Some(slide) = slide {
            let count = view.deck().map_or(0, |deck| deck.slides().count());
            if slide > count {
                return Err(format!("There are {count} slides in it."));
            }
            self.show_slide(&tab, slide - 1, window, cx);
            return Ok(String::new());
        }
        let words = words.unwrap_or_default();
        let text = view.editor.read(cx).snapshot().text();
        let found = find_words(&text, words);
        let found = found.or_else(|| Some((find_suggestion(view, words, cx)?, 1)));
        let (place, count) = found.ok_or_else(|| {
            format!("Neither a line in front nor an open suggestion has “{words}”.")
        })?;
        if let Some(deck) = view.deck() {
            let spans = deck.slide_spans();
            let slide = spans.iter().rposition(|span| span.start <= place.anchor);
            self.show_slide(&tab, slide.unwrap_or(0), window, cx);
        } else {
            let mode = view.text_mode;
            self.jump_to_tab(tab.entity_id(), mode, place, window, cx);
        }
        Ok(match count {
            1 => String::new(),
            _ => format!(
                "{count} lines have these words, and this is the first. Give more of a line for another one.\n"
            ),
        })
    }

    /// The file of the part that the assistant calls so.
    fn file_named(&self, known: &Known, name: &str, cx: &App) -> Option<String> {
        let is_it =
            |other: &str, file: &str| other.to_lowercase() == name.to_lowercase() || file == name;
        let mut documents = known.contents.documents.iter();
        if let Some(document) = documents.find(|one| is_it(&one.name, &one.file)) {
            return Some(document.file.clone());
        }
        let root = known.root.as_deref()?;
        if let Some(book) = self.book_at(root) {
            let mut tabs = book.view.read(cx).book.doc().tabs.iter();
            let tab = tabs.find(|tab| is_it(&tab.name, &tab.file));
            return tab.map(|tab| tab.file.clone());
        }
        let folio = Folio::open(root).ok()?;
        let mut parts = folio.parts().iter();
        let part =
            parts.find(|part| part.kind() == PartKind::Sheet && is_it(part.name(), part.file()));
        part.map(|part| part.file().to_owned())
    }

    fn show_panel_for_agent(
        &mut self,
        panel: Panel,
        is_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.panel_visible(panel, cx) == is_open {
            return Ok(());
        }
        if !is_open {
            // As a click on its button does.
            self.click_panel(panel, window, cx);
            return Ok(());
        }
        if !self.panel_is_of_use(panel, cx) {
            return Err(format!(
                "The panel “{}” has nothing for what is in front.",
                name_of(panel)
            ));
        }
        let focused = window.focused(cx);
        let was_writing = (self.panel_focus(Panel::Agent, cx)).contains_focused(window, cx);
        let was_last = self.apart_last;
        self.click_panel(panel, window, cx);
        // In a narrow window, only one on its own side takes the place of the conversation.
        if self.panel_side(panel, cx) != self.panel_side(Panel::Agent, cx) {
            self.apart_last = was_last;
        }
        self.see_room(window, cx);
        // One is in the panel then.
        if (!was_writing || self.panel_visible(Panel::Agent, cx))
            && let Some(focused) = focused
        {
            focused.focus(window, cx);
        }
        Ok(())
    }

    fn adjust_for_agent(
        &mut self,
        arguments: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let [size, font, spacing, width, margins, zoom, view, output] = [
            "text_size",
            "font",
            "line_spacing",
            "width",
            "margins",
            "zoom",
            "view",
            "output",
        ]
        .map(|key| given(arguments, key));
        // All of it is read before any of it is done.
        let command = view
            .map(|view| match view.as_str() {
                "rich text" => Ok(Command::ShowRichText),
                "plain text" => Ok(Command::ShowPlainText),
                _ => Err("view is \"rich text\" or \"plain text\". Nothing was changed."),
            })
            .transpose()?;
        let output = output
            .map(|output| match output.as_str() {
                "open" => Ok(true),
                "closed" => Ok(false),
                _ => Err("output is \"open\" or \"closed\". Nothing was changed."),
            })
            .transpose()?;
        let tab = self.document_tab().map(|tab| tab.read(cx));
        let is_plain_file = tab.is_some_and(|view| view.is_plain_file());
        let is_plain = match command {
            Some(command) => command == Command::ShowPlainText || is_plain_file,
            None => tab.is_some_and(|view| view.text_mode == Mode::PlainText),
        };
        let has_text = tab.is_some_and(|view| !view.is_slides() || is_plain);
        let of_text = [&size, &font, &spacing, &width, &margins];
        let changes_text = of_text.iter().any(|one| one.is_some());
        if changes_text && !has_text {
            return Err("Text size, font, line spacing, width and margins are for documents, and none is in front. Use `zoom`. Nothing was changed.".into());
        }
        // Plain text has a size and a spacing of its own.
        let as_output = |text: &str| text == "output" && !is_plain;
        let size = size
            .map(|text| match as_output(&text) {
                true => Ok(None),
                false => number_in(&text, &Settings::TEXT_SIZES, "text_size").map(Some),
            })
            .transpose()?;
        let spacing = spacing
            .map(|text| match as_output(&text) {
                true => Ok(None),
                false => number_in(&text, &Settings::LINE_SPACINGS, "line_spacing").map(Some),
            })
            .transpose()?;
        let width = width
            .map(|text| {
                Ok::<_, String>(match text.as_str() {
                    "output" => ReadingWidth::Page.into(),
                    "narrow" => ReadingWidth::Narrow.into(),
                    "standard" => ReadingWidth::Standard.into(),
                    "wide" => ReadingWidth::Wide.into(),
                    "window" => ReadingWidth::FitWindow.into(),
                    length => {
                        let length = Length::read(length, None);
                        let length =
                            length.filter(|one| Settings::TEXT_WIDTHS.contains(&one.points()));
                        Measured::Own(length.ok_or("width is one of the names, or a length from 5 to 50 cm. Nothing was changed.")?)
                    }
                })
            })
            .transpose()?;
        let margins = margins
            .map(|text| {
                Ok::<_, String>(match text.as_str() {
                    "output" => PageMargins::Page.into(),
                    "narrow" => PageMargins::Narrow.into(),
                    "standard" => PageMargins::Standard.into(),
                    "wide" => PageMargins::Wide.into(),
                    length => {
                        let length = Length::read(length, None);
                        let length =
                            length.filter(|one| Settings::TEXT_MARGINS.contains(&one.points()));
                        Measured::Own(length.ok_or("margins is one of the names, or a length up to 8 cm. Nothing was changed.")?)
                    }
                })
            })
            .transpose()?;
        let fonts = match is_plain {
            true => DocumentFont::MONOSPACE,
            false => DocumentFont::ALL,
        };
        let font = font
            .map(|name| {
                let mut all = fonts.iter().copied();
                let font = all.find(|font| font_name(*font).to_lowercase() == name.to_lowercase());
                font.ok_or_else(|| {
                    let names = font_names(fonts);
                    format!("font is one of: {names}. Nothing was changed.")
                })
            })
            .transpose()?;
        let zoom = zoom
            .map(|text| number_in(&text, &Settings::TEXT_ZOOM, "zoom"))
            .transpose()?;

        let is_in_front = tab.is_some() || self.active_sheet_is_open();
        if command.is_some() || output.is_some() {
            if !is_in_front {
                return Err(
                    "No document, sheet or presentation is in front. Nothing was changed.".into(),
                );
            }
            self.may_move(window, cx)?;
            let focused = window.focused(cx);
            if let Some(command) = command {
                self.run(command, window, cx);
            }
            if let Some(open) = output {
                let place = self.output_in_front(cx).and_then(|(_, place)| place);
                if place.is_some() != open {
                    self.run(Command::ToggleOutput, window, cx);
                }
            }
            if let Some(focused) = focused {
                focused.focus(window, cx);
            }
        }
        let slides = self.document_tab().cloned();
        let slides = slides.filter(|tab| tab.read(cx).shows_slides());
        if let Some(tab) = slides.filter(|_| zoom.is_some()) {
            tab.update(cx, |view, cx| view.set_slides_zoom(zoom, cx));
        } else if changes_text || zoom.is_some() {
            self.change_settings(
                |settings| {
                    match size {
                        Some(Some(size)) if is_plain => settings.plain_text_size = size,
                        Some(size) => settings.rich_text_size = size,
                        None => {}
                    }
                    match spacing {
                        Some(Some(one)) if is_plain => settings.plain_text_line_spacing = one,
                        Some(one) => settings.rich_text_line_spacing = one,
                        None => {}
                    }
                    match font {
                        Some(font) if is_plain => settings.plain_text_font = font,
                        Some(font) => settings.editor_font = font,
                        None => {}
                    }
                    if let Some(margins) = margins {
                        settings.page_margins = margins;
                    }
                    if let Some(width) = width {
                        settings.reading_width = width;
                    }
                    if let Some(zoom) = zoom {
                        settings.text_zoom = zoom;
                    }
                },
                window,
                cx,
            );
        }
        cx.notify();
        Ok(())
    }

    fn active_sheet_is_open(&self) -> bool {
        self.tabs.active_sheet().is_some()
    }

    /// What is on the screen, in words. Of what the conversation is not about, no name is told.
    fn on_screen(&self, known: &[Known], cx: &App) -> String {
        let settings = cx.global::<Settings>();
        let mut zoom = settings.text_zoom.to_string() + " %";
        let mut text = None;
        let mut said = match self.tabs.active_tab() {
            None => "Nothing is open.\n".to_owned(),
            Some(TabId::Document(id)) => {
                let view = self.tabs.get(id).expect("an open document").read(cx);
                if view.shows_slides() {
                    zoom =
                        (view.slides_zoom()).map_or("fits the window".into(), |z| format!("{z} %"));
                } else {
                    text = Some(view.mode == Mode::PlainText);
                }
                match known.iter().find(|one| is_of(view, id, one)) {
                    Some(known) => document_on_screen(view, known, cx),
                    None => OTHER.to_owned(),
                }
            }
            Some(TabId::Sheet(id, sheet)) => {
                let book = self.book(id).expect("an open book");
                let is_known = |one: &Known| one.root.as_deref() == Some(book.root());
                let name = book.sheet(sheet, cx).filter(|_| known.iter().any(is_known));
                name.map_or(OTHER.to_owned(), |(name, _)| {
                    format!("In front: the sheet “{name}”.\n")
                })
            }
            Some(TabId::Fields(_)) => "In front: the fields of a folio.\n".to_owned(),
            Some(TabId::Properties(_)) => "In front: the properties of a folio.\n".to_owned(),
            Some(TabId::Image(..)) => "In front: a picture.\n".to_owned(),
        };
        if let Some((_, place)) = self.output_in_front(cx) {
            said += match place {
                Some(_) if self.output_fills(cx) => "The output fills the window.\n",
                Some(_) => "The output is open beside it.\n",
                None => "The output is closed.\n",
            };
        }
        let names = |is_open: bool| {
            let names = panels().filter(|panel| {
                self.panel_visible(*panel, cx) == is_open
                    && (is_open || self.panel_is_of_use(*panel, cx))
            });
            let names: Vec<_> = names.map(name_of).collect();
            match names.is_empty() {
                true => "none".to_owned(),
                false => names.join(", "),
            }
        };
        said += &format!(
            "Panels open: {}. Closed: {}.\nZoom: {zoom}.",
            names(true),
            names(false)
        );
        if let Some(is_plain) = text {
            let (font, size, spacing) = match is_plain {
                true => (
                    settings.plain_text_font,
                    Some(settings.plain_text_size),
                    Some(settings.plain_text_line_spacing),
                ),
                false => (
                    settings.editor_font,
                    settings.rich_text_size,
                    settings.rich_text_line_spacing,
                ),
            };
            let width = match settings.reading_width {
                Measured::Own(length) => length.to_string(),
                Measured::Named(ReadingWidth::Page) => "as in the output".into(),
                Measured::Named(ReadingWidth::Narrow) => "narrow".into(),
                Measured::Named(ReadingWidth::Standard) => "standard".into(),
                Measured::Named(ReadingWidth::Wide) => "wide".into(),
                Measured::Named(ReadingWidth::FitWindow) => "the window".into(),
            };
            let font = match font {
                DocumentFont::Page => "as in the output".to_owned(),
                font => font_name(font),
            };
            let margins = match settings.page_margins {
                Measured::Own(length) => length.to_string(),
                Measured::Named(PageMargins::Page) => "as in the output".into(),
                Measured::Named(PageMargins::Narrow) => "narrow".into(),
                Measured::Named(PageMargins::Standard) => "standard".into(),
                Measured::Named(PageMargins::Wide) => "wide".into(),
            };
            said += &format!(
                " Text size on the screen: {}. Font: {font}. Line spacing: {}. Width: {width}. Margins: {margins}.",
                or_output(size, " pt"),
                or_output(spacing, "")
            );
        }
        said + "\n"
    }
}

const OTHER: &str = "In front: something that this conversation is not about.\n";

fn is_of(view: &DocumentView, tab: EntityId, known: &Known) -> bool {
    match &known.root {
        Some(root) => view.folio_path().as_ref() == Some(root),
        None => known.alone == Some(tab),
    }
}

fn document_on_screen(view: &DocumentView, known: &Known, cx: &App) -> String {
    let file = view.document_file().unwrap_or_default();
    let mut documents = known.contents.documents.iter();
    let part = documents.find(|one| known.root.is_none() || one.file == file);
    let name = part.map_or(view.title.to_string(), |part| part.name.clone());
    if view.shows_slides() {
        let count = view.deck().map_or(0, |deck| deck.slides().count());
        let slide = view.slide_at_caret(cx) + 1;
        return format!("In front: the presentation “{name}”, slide {slide} of {count}.\n");
    }
    let kind = if view.is_slides() {
        "presentation"
    } else {
        "document"
    };
    let mode = match view.mode {
        Mode::RichText => "as rich text",
        Mode::PlainText => "as plain text",
        Mode::Output => "as it prints",
    };
    let editor = view.editor.read(cx);
    let (text, caret) = (editor.snapshot().text(), editor.selections()[0].head);
    let start = text[..caret].rfind('\n').map_or(0, |end| end + 1);
    let line = text[start..].lines().next().unwrap_or_default().trim();
    let place = match line.is_empty() {
        true => String::new(),
        false => format!(" The caret is in the line: {}", excerpt(line)),
    };
    format!("In front: the {kind} “{name}”, {mode}.{place}\n")
}
