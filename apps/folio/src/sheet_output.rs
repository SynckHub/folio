//! The printed pages of the sheet in front.
use std::{path::PathBuf, sync::Arc};

use gpui_kit::{component::ActiveTheme, *};
use sheet_view::{BookEvent, BookView};

use crate::{
    books::SheetPages,
    output::{Fit, Laid, Output, OutputJump, Paged, Place, draw_pages, render_output},
    palette::Palette,
    preferences::Settings,
};

pub(crate) struct SheetOutput {
    pub pages: Output,
    /// It has the room of the sheet too.
    pub fills: bool,
    view: Entity<BookView>,
    /// The folio whose paper and pictures the sheets have.
    pub folio: PathBuf,
    focus: FocusHandle,
    /// The sheet and the size of the last pages, also when they failed.
    made: Option<(u32, Fit)>,
    /// The sheets are not as they were then.
    is_stale: bool,
    drawing: Option<Task<()>>,
    _changes: Subscription,
}

impl EventEmitter<OutputJump> for SheetOutput {}

impl Focusable for SheetOutput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SheetOutput {
    pub fn new(view: Entity<BookView>, folio: PathBuf, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&view, |output, _, event, cx| {
            if matches!(event, BookEvent::Changed) {
                output.refresh(cx);
            }
        });
        Self {
            pages: Output::default(),
            fills: false,
            view,
            folio,
            focus: cx.focus_handle(),
            made: None,
            is_stale: false,
            drawing: None,
            _changes: changes,
        }
    }

    pub fn place(&self, cx: &App) -> Option<Place> {
        match self.fills {
            true => Some(Place::Window),
            false => cx.global::<Settings>().output.open.then_some(Place::Beside),
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.is_stale = true;
        cx.notify();
    }

    /// Gives the pictures of the pages back while nobody looks at them.
    pub fn clear(&mut self, window: &mut Window) {
        self.pages.clear(window);
        self.made = None;
        self.drawing = None;
    }
}

impl Paged for SheetOutput {
    const JUMPS: bool = false;

    fn output(&mut self) -> &mut Output {
        &mut self.pages
    }

    fn output_focus(&self) -> &FocusHandle {
        &self.focus
    }

    fn update_output(&mut self, fit: Fit, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawing.is_some() {
            return;
        }
        let sheet = self.view.read(cx).sheet();
        let is_same = !self.is_stale && self.made.is_some_and(|(made, _)| made == sheet);
        if is_same && !self.pages.is_resized(self.made.unwrap().1, fit) {
            return;
        }
        // At another size the pages say the same.
        let before = self.pages.shown.as_ref().filter(|_| is_same);
        let before = before.map(|shown| shown.layout.clone());
        let parts = match before {
            Some(_) => Vec::new(),
            None => self.view.update(cx, |view, _| view.parts_in_front(window)),
        };
        let pages = SheetPages {
            folio: self.folio.clone(),
            parts,
        };
        let in_view = self.pages.pages_in_view();
        self.made = Some((sheet, fit));
        self.is_stale = false;
        let drawn = cx.background_spawn(async move {
            let layout = match before {
                Some(layout) => layout,
                None => Arc::new(pages.layout()?),
            };
            let images = draw_pages(&layout, |page| in_view.contains(&page), fit);
            Laid::Ok((layout, images))
        });
        self.drawing = Some(cx.spawn_in(window, async move |output, cx| {
            let laid = drawn.await;
            let _ = output.update_in(cx, |output, window, cx| {
                output.drawing = None;
                output.pages.show(laid, None, fit, window);
                cx.notify();
            });
        }));
    }

    /// The pages of a sheet do not know their cells.
    fn scroll_together(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

impl Render for SheetOutput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::shade(cx.theme().is_dark(), cx);
        let pages = render_output(self, Place::Window, window, cx);
        div().size_full().bg(p.surround).child(pages)
    }
}
