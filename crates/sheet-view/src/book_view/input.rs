//! The keyboard: moving on the page, starting to write, and the keys that mean
//! something else while one writes in a cell.
use std::ops::Range;

use gpui_kit::{prelude::*, *};
use sheet_core::Way;

use super::BookView;
use crate::l10n::tr;

gpui_kit::actions!(
    cell_editor,
    [
        Enter,
        EnterBack,
        Tab,
        TabBack,
        Cancel,
        NewLine,
        Everywhere,
        Mode,
        Fix,
        Up,
        Down,
        Left,
        Right,
        JumpUp,
        JumpDown,
        JumpLeft,
        JumpRight,
        ExtendUp,
        ExtendDown,
        ExtendLeft,
        ExtendRight
    ]
);

const CONTEXT: &str = "CellEditor > Editor";

/// After the keys of the editor, so that these come first.
pub(crate) fn bind_keys(cx: &mut App) {
    macro_rules! keys {
        ($command:literal, $($key:literal => $action:ident),* ; $($held:literal => $with:ident),*) => {
            cx.bind_keys([
                $(KeyBinding::new($key, $action, Some(CONTEXT)),)*
                $(KeyBinding::new(concat!($command, "-", $held), $with, Some(CONTEXT))),*
            ])
        };
    }
    macro_rules! both {
        ($($all:tt)*) => {
            if cfg!(target_os = "macos") {
                keys! { "cmd", $($all)*, "t" => Fix }
            } else {
                keys! { "ctrl", $($all)* }
            }
        };
    }
    both! {
        "enter" => Enter, "shift-enter" => EnterBack, "tab" => Tab, "shift-tab" => TabBack,
        "escape" => Cancel, "alt-enter" => NewLine, "ctrl-alt-enter" => NewLine,
        "f2" => Mode, "f4" => Fix,
        "up" => Up, "down" => Down, "left" => Left, "right" => Right,
        "shift-up" => ExtendUp, "shift-down" => ExtendDown, "shift-left" => ExtendLeft,
        "shift-right" => ExtendRight;
        "enter" => Everywhere, "up" => JumpUp, "down" => JumpDown, "left" => JumpLeft,
        "right" => JumpRight
    }
}

/// What the keys do in the cells that is no command, and that nobody would guess.
pub fn fixed_keys() -> Vec<(SharedString, &'static str)> {
    let [far, first, last, everywhere] = match cfg!(target_os = "macos") {
        true => ["cmd-right", "cmd-home", "cmd-end", "cmd-enter"],
        false => ["ctrl-right", "ctrl-home", "ctrl-end", "ctrl-enter"],
    };
    let keys = [
        ("keys-far", far),
        ("keys-extend", "shift-right"),
        ("keys-row-start", "home"),
        ("keys-first-cell", first),
        ("keys-last-cell", last),
        ("keys-columns", "ctrl-space"),
        ("keys-rows", "shift-space"),
        ("keys-new-line", "alt-enter"),
        ("keys-everywhere", everywhere),
        ("keys-fix", "f4"),
        ("keys-check", "space"),
    ];
    keys.map(|(label, keys)| (tr(label), keys)).into()
}

/// The keys of the cell that is being written.
pub(super) fn listen(root: Div, cx: &Context<BookView>) -> Div {
    macro_rules! arrows {
        ($root:expr, $($action:ident => $way:ident, $jump:literal, $extend:literal);* $(;)?) => {
            $root$(.on_action(cx.listener(|view, _: &$action, window, cx| {
                if !view.type_arrow(Way::$way, $jump, $extend, window, cx) {
                    cx.propagate();
                }
            })))*
        };
    }
    let root = root
        .on_action(cx.listener(|view, _: &Enter, window, cx| view.type_enter(false, window, cx)))
        .on_action(cx.listener(|view, _: &EnterBack, window, cx| view.type_enter(true, window, cx)))
        .on_action(cx.listener(|view, _: &Tab, window, cx| view.type_tab(false, window, cx)))
        .on_action(cx.listener(|view, _: &TabBack, window, cx| view.type_tab(true, window, cx)))
        .on_action(cx.listener(|view, _: &Cancel, window, cx| view.type_escape(window, cx)))
        .on_action(cx.listener(|view, _: &NewLine, window, cx| view.type_text("\n", window, cx)))
        .on_action(cx.listener(|view, _: &Everywhere, window, cx| view.type_all(window, cx)))
        .on_action(cx.listener(|view, _: &Mode, _, cx| view.type_mode(cx)))
        .on_action(cx.listener(|view, _: &Fix, window, cx| view.type_fixed(window, cx)));
    arrows! {
        root,
        Up => Up, false, false; Down => Down, false, false;
        Left => Left, false, false; Right => Right, false, false;
        JumpUp => Up, true, false; JumpDown => Down, true, false;
        JumpLeft => Left, true, false; JumpRight => Right, true, false;
        ExtendUp => Up, false, true; ExtendDown => Down, false, true;
        ExtendLeft => Left, false, true; ExtendRight => Right, false, true;
    }
}

impl BookView {
    /// A key while cells are selected. What is a command comes by itself.
    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) || self.typing.is_some() {
            return;
        }
        let key = &event.keystroke;
        let held = key.modifiers;
        let jump = held.secondary(cx) || (cfg!(target_os = "macos") && held.control);
        if held.alt && !matches!(&*key.key, "pageup" | "pagedown") {
            return;
        }
        let extend = held.shift;
        if self.key_on_things(&key.key, jump, extend, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        match &*key.key {
            "up" => self.step(Way::Up, jump, extend, window, cx),
            "down" => self.step(Way::Down, jump, extend, window, cx),
            "left" => self.step(Way::Left, jump, extend, window, cx),
            "right" => self.step(Way::Right, jump, extend, window, cx),
            "enter" if !jump && !extend && self.enter_words(window, cx) => {}
            "enter" if !jump => self.enter(extend, window, cx),
            "tab" if !jump => self.advance(false, extend, window, cx),
            "home" => self.go_to_edge(false, jump, extend, cx),
            "end" => self.go_to_edge(true, jump, extend, cx),
            "pageup" => self.page_step(false, extend, window, cx),
            "pagedown" => self.page_step(true, extend, window, cx),
            "backspace" | "delete" if !jump => self.clear_cells(cx),
            "escape" if self.is_lifted() => {
                self.drag = None;
                cx.notify();
            }
            "escape" => self.let_go(cx),
            "space" if held.control != extend => self.select_whole(held.control, cx),
            "space" if !jump && !extend && self.toggle_yes_no(cx) => {}
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// A key while things are chosen that lie on the cells.
    fn key_on_things(
        &mut self,
        key: &str,
        exact: bool,
        far: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chosen) = self.chosen_things() else {
            return false;
        };
        let id = chosen.id;
        let first = chosen.keys.first().copied();
        let by = match (exact, far) {
            (true, _) => 1.,
            (_, true) => 25.,
            _ => 5.,
        };
        match key {
            "up" => self.nudge_things((0., -by), cx),
            "down" => self.nudge_things((0., by), cx),
            "left" => self.nudge_things((-by, 0.), cx),
            "right" => self.nudge_things((by, 0.), cx),
            "enter" | "escape" if self.is_cropping() => {
                self.drag = None;
                self.stop_cropping(cx);
            }
            "backspace" | "delete" => self.run(crate::commands::Command::ClearCells, window, cx),
            "enter" | "f2" => self.open_thing(window, cx),
            "escape" => {
                if self.drag.take().is_none() {
                    self.let_go_of_things(cx);
                }
                cx.notify();
            }
            "tab" => {
                let keys: Vec<_> = self.read_things(id).iter().map(|on| on.key).collect();
                let at = keys.iter().position(|key| Some(*key) == first).unwrap_or(0);
                let step = if far { keys.len() - 1 } else { 1 };
                self.choose_things(id, vec![keys[(at + step) % keys.len()]], cx);
            }
            _ => return false,
        }
        true
    }

    /// Escape on the page: nothing copied, nothing found, no marks.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some(super::paste::CopiedCells(Some(_))) =
            cx.try_global::<super::paste::CopiedCells>()
        {
            cx.set_global(super::paste::CopiedCells::default());
        }
        self.last_paste = None;
        self.last_fill = None;
        self.brush = super::Brush::Down;
        self.traced = false;
        self.remove_arrows(cx);
        self.changed.clear();
        self.notice = None;
        self.drag = None;
        cx.notify();
    }
}

/// The first character goes to a new editor in the cell, also one that takes
/// more than one key.
impl EntityInputHandler for BookView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(String::new())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        if let Some(chosen) = self.chosen_things().cloned() {
            if let [key] = chosen.keys[..] {
                self.write_in_thing(chosen.id, key, Some(text), window, cx);
            }
            return;
        }
        self.type_in(Some(text), window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        if self.chosen_things().is_some() {
            return;
        }
        self.type_in(Some(""), window, cx);
        if let Some(typing) = &self.typing {
            typing.editor.clone().update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(range, text, selected, window, cx);
            });
        }
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (id, row, column) = self.active()?;
        let frame = self.pane.frame.grid(id)?;
        let cell = frame.rect(frame.shape.joined(row, column));
        Some(if element.intersects(&cell) {
            cell
        } else {
            element
        })
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
