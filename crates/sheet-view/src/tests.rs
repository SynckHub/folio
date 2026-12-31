//! What a person does in a window, and what the text of the sheet is after it.
use std::{path::PathBuf, time::Duration};

use gpui_kit::{
    AnyWindowHandle, Bounds, ClipboardItem, ElementId, Keystroke, TestAppContext, WindowBounds,
    WindowOptions, prelude::*, test::TestWindowExt as _, *,
};
use sheet_core::Book;
use sheet_format::{Package, TabFile};
use shell::{keymap::Keymaps, palette::Palette, settings::Interface};

use crate::{BookEvent, BookView, Command, Look, Panel, RibbonTab};

mod answers;
mod commands;
mod everyday;
mod formulas;
mod looks;
mod notes;
mod panels;
mod printing;
mod sheets;
mod things;
mod views;

const SELLERS: &str = "\
::: text About
Payments to the sellers.
:::

::: grid Terms {rows=2 columns=2}
name Price = B1

| Price per share | 12.5
| Escrow | 10%
:::

::: grid Sellers {rows=4 columns=3}
C {format=\"£#,##0.00\"}

C2:C3 = B2*Price

| Seller | Shares | Payment
| Anna Ruiz | 4000
| Ben Cole | 6000
| Total | =SUM(B2:B3) | =SUM(C2:C3)
:::

::: text Notes
What the payments are for.
:::
";

/// The smallest window that a sheet can be in.
struct Host {
    view: Entity<BookView>,
    ribbon: RibbonTab,
    panel: Option<Panel>,
    _events: Subscription,
}

impl Host {
    fn new(package: &Package, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut book = Book::open(&package.tabs);
        book.set_home(package);
        let view = cx.new(|cx| BookView::new(book, window, cx));
        view.focus_handle(cx).focus(window, cx);
        view.update(cx, |view, cx| view.read_documents(false, cx));
        let events = cx.subscribe(&view, |host, _, event, cx| {
            match event {
                BookEvent::ShowComments => host.panel = Some(Panel::Comments),
                BookEvent::ShowAnswers => host.panel = Some(Panel::Answers),
                BookEvent::ShowChecks => host.panel = Some(Panel::Checks),
                BookEvent::BarLines(lines) => cx.global_mut::<Look>().bar_lines = *lines,
                _ => {}
            }
            cx.notify();
        });
        Self {
            view,
            ribbon: RibbonTab::Home,
            panel: None,
            _events: events,
        }
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let panel = self.panel.map(|panel| {
            let (body, action) = crate::panel(&self.view, panel, 320., p, window, cx);
            let panel = div().w(px(320.)).h_full().flex().flex_col();
            panel.children(action).child(body)
        });
        let (notice, status) = crate::status(&self.view, p, cx);
        let root = div().key_context("Sheet").size_full().flex().flex_col();
        crate::listen(root, &self.view)
            .child(crate::ribbon(&self.view, self.ribbon, p, cx))
            .child(
                div()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .flex()
                    .child(div().flex_1().h_full().child(self.view.clone()))
                    .children(panel),
            )
            .child(div().flex().children(notice).children(status))
    }
}

/// The window with one book, driven as a person does.
struct Desk<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    host: Entity<Host>,
    folder: tempfile::TempDir,
}

fn one_sheet(text: &str) -> Package {
    let mut package = Package::default();
    package.tabs = vec![TabFile {
        file: "Book.fsheet".into(),
        name: "Book".into(),
        text: text.into(),
        ..Default::default()
    }];
    package
}

impl<'a> Desk<'a> {
    fn open(cx: &'a mut TestAppContext, text: &str) -> Self {
        Self::open_in(cx, tempfile::tempdir().unwrap(), one_sheet(text))
    }

    fn open_in(cx: &'a mut TestAppContext, folder: tempfile::TempDir, package: Package) -> Self {
        // Files are read on another thread.
        cx.executor().allow_parking();
        let opened = cx.update(|cx| {
            gpui_kit::init(cx);
            folio_editor::bind_keys(cx);
            crate::init(cx);
            cx.global_mut::<Look>().enter_moves = true;
            let keys = Keymaps::bindings(crate::default_keymap(), "Sheet", crate::action, cx);
            cx.bind_keys(keys.unwrap());
            shell::app::register_interface_fonts(cx).unwrap();
            Interface::default().apply(cx.window_appearance(), cx);
            let bounds = Bounds::new(Point::default(), size(px(1300.), px(850.)));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Host::new(&package, window, cx))
            })
        });
        let (window, host) = cx.foreground_executor().block_test(opened).unwrap();
        let mut desk = Self {
            cx,
            window,
            host,
            folder,
        };
        desk.cx.run_until_parked();
        desk.draw();
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join(name)
    }

    fn wait(&mut self, seconds: u64) {
        for _ in 0..=seconds {
            self.cx.run_until_parked();
            self.cx.executor().advance_clock(Duration::from_secs(1));
            self.cx.run_until_parked();
        }
        self.draw();
    }

    fn draw(&mut self) {
        self.cx
            .update_window(self.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    fn with<R>(&mut self, act: impl FnOnce(&mut Host, &mut Window, &mut Context<Host>) -> R) -> R {
        self.cx
            .update_window(self.window, |_, window, cx| {
                self.host.update(cx, |host, cx| act(host, window, cx))
            })
            .unwrap()
    }

    fn view<R>(
        &mut self,
        act: impl FnOnce(&mut BookView, &mut Window, &mut Context<BookView>) -> R,
    ) -> R {
        self.with(|host, window, cx| host.view.update(cx, |view, cx| act(view, window, cx)))
    }

    fn run(&mut self, command: Command) {
        self.view(|view, window, cx| view.run(command, window, cx));
        self.cx.run_until_parked();
        self.draw();
    }

    /// `written` looks at formulas, as one does to replace.
    fn look_for(&mut self, words: &'static str, written: bool) {
        let wanted = shell::find::Wanted {
            words: words.into(),
            ..Default::default()
        };
        self.view(|view, window, cx| view.look_for(Some(wanted), written, true, window, cx));
        self.cx.run_until_parked();
        self.draw();
    }

    fn keys(&mut self, keys: &'static str) {
        let os = self.cx.read(|cx| cx.platform_info().os);
        for key in keys.split(' ') {
            let key = Keystroke::parse_with_os(key, os).unwrap();
            self.press(key);
        }
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            let key = if c == ' ' {
                "space".into()
            } else {
                c.to_lowercase().to_string()
            };
            self.press(Keystroke {
                key,
                key_char: Some(c.to_string()),
                ..Default::default()
            });
        }
    }

    fn press(&mut self, key: Keystroke) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_keystroke(key, cx);
                window.render_frame(cx);
            })
            .unwrap();
        self.cx.run_until_parked();
        self.draw();
    }

    fn click(&mut self, id: impl Into<ElementId>) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        self.cx.run_until_parked();
        self.draw();
    }

    fn show(&mut self, panel: Panel) {
        self.with(|host, _, cx| {
            host.panel = Some(panel);
            cx.notify();
        });
        self.draw();
    }

    /// Selects cells, such as `Sellers!B2:B3`.
    fn select(&mut self, place: &str) {
        let (_, places) = self.view(|view, _, _| view.places_to_go());
        let (id, cells) = places.written(place).expect("cells of the book").value;
        self.view(|view, window, cx| view.go_to(id, cells, window, cx));
        self.draw();
    }

    /// The cells that are selected, and what the first one shows.
    fn at(&mut self) -> String {
        self.view(|view, _, _| {
            let (id, row, column) = view.active().expect("a cell");
            let name = view.book.place_name((id, row, column));
            format!("{name} {}", view.book.shown_text(id, row, column))
        })
    }

    fn text(&mut self) -> String {
        self.view(|view, _, _| view.book.text(view.tab).unwrap())
    }

    /// Whether the text or anything else in the file is not as it was.
    fn is_changed(&mut self) -> bool {
        self.view(|view, _, _| view.has_plain_waiting() || view.book.steps().0.is_some())
    }

    fn notice(&mut self) -> Option<String> {
        self.view(|view, _, _| view.notice.as_ref().map(ToString::to_string))
    }

    fn copy(&mut self, item: ClipboardItem) {
        self.cx.update(|cx| cx.write_to_clipboard(item));
    }

    fn copied(&mut self) -> String {
        let item = self.cx.update(|cx| cx.read_from_clipboard());
        item.and_then(|item| item.text()).unwrap_or_default()
    }
}
