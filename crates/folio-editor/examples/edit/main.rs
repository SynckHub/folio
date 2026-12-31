extern crate gpui_kit as gpui;

mod strings;

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    str::from_utf8,
};

use folio_editor::{Editor, bind_keys};
use gpui_kit::{prelude::*, *};
use strings::EN;

actions!(example, [Save]);

fn main() -> std::process::ExitCode {
    let Some(path) = env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("{}", EN.usage);
        return std::process::ExitCode::FAILURE;
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{} {} ({error})", EN.open_error, path.display());
            return std::process::ExitCode::FAILURE;
        }
    };
    if let Err(error) = from_utf8(&bytes) {
        eprintln!("{} {} ({error})", EN.open_error, path.display());
        return std::process::ExitCode::FAILURE;
    }
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    app.run(move |cx| {
        bind_example_keys(cx);
        let opened = cx.open_window(WindowOptions::default(), move |window, cx| {
            open_editor(&bytes, path, window, cx)
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("{} ({error})", EN.window_error);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    std::process::ExitCode::SUCCESS
}

fn bind_example_keys(cx: &mut App) {
    bind_keys(cx);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([KeyBinding::new(shortcut, Save, None)]);
}

fn open_editor(bytes: &[u8], path: PathBuf, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    let editor = cx.new(|cx| Editor::from_bytes(bytes, cx).expect("validated UTF-8"));
    window.set_window_title(&format!("{} · {}", path.display(), EN.title));
    window.focus(&editor.focus_handle(cx), cx);
    let view = editor.downgrade();
    cx.on_action(move |_: &Save, cx| {
        let Some(editor) = view.upgrade() else { return };
        if let Err(error) = save(&path, &editor.read(cx).bytes()) {
            eprintln!("{} {} ({error})", EN.save_error, path.display());
        }
    });
    editor
}

fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Resolve the target so saving through a symlink keeps the symlink intact.
    let target = path.canonicalize()?;
    publish::Publisher::default()
        .replace(&target, |file| file.write_all(bytes))?
        .checked()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::{fs, sync::Arc};

    use gpui_apple::AppleTextSystem;
    use gpui_kit::{HeadlessAppContext, Keystroke, px, size};

    use super::{bind_example_keys, open_editor};

    #[test]
    fn cmd_s_saves_edited_bytes_back_to_the_opened_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("draft.fdoc");
        fs::write(&path, b"\xef\xbb\xbfDraft\r\n").unwrap();
        let mut cx = HeadlessAppContext::new(Arc::new(AppleTextSystem::new()));
        cx.update(bind_example_keys);
        let window = cx
            .open_window(size(px(420.), px(180.)), |window, cx| {
                let bytes = fs::read(&path).unwrap();
                open_editor(&bytes, path.clone(), window, cx)
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            assert!(window.dispatch_keystroke(Keystroke::parse("a").unwrap(), cx));
            assert!(window.dispatch_keystroke(Keystroke::parse("cmd-s").unwrap(), cx));
        })
        .unwrap();
        assert_eq!(fs::read(path).unwrap(), b"\xef\xbb\xbfaDraft\r\n");
    }
}
