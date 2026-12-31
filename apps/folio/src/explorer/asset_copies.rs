use std::{
    fs, io,
    path::{Path, PathBuf},
};

use folio_format::Resources as _;
use folio_package::Folio;
use gpui_kit::Global;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

pub(crate) struct AssetCopies {
    directory: PathBuf,
    owned: bool,
}

impl Global for AssetCopies {}

impl AssetCopies {
    pub(crate) fn new(temp: &Path) -> Self {
        Self {
            directory: temp.join(format!("folio-{}", std::process::id())),
            owned: false,
        }
    }

    pub(crate) fn clean_stale(temp: &Path) -> io::Result<()> {
        let directories: Vec<_> = fs::read_dir(temp)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let pid: u32 = name.to_str()?.strip_prefix("folio-")?.parse().ok()?;
                if pid == 0
                    || name != format!("folio-{pid}").as_str()
                    || !entry.file_type().ok()?.is_dir()
                {
                    return None;
                }
                Some((Pid::from_u32(pid), entry.path()))
            })
            .collect();
        if directories.is_empty() {
            return Ok(());
        }
        let current = Pid::from_u32(std::process::id());
        let pids: Vec<_> = directories
            .iter()
            .map(|(pid, _)| *pid)
            .chain(std::iter::once(current))
            .collect();
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            true,
            ProcessRefreshKind::nothing(),
        );
        if system.process(current).is_some() {
            for (pid, directory) in directories {
                if pid == current || system.process(pid).is_none() {
                    let _ = fs::remove_dir_all(directory);
                }
            }
        }
        Ok(())
    }

    pub(super) fn write(&mut self, folio: &Folio, asset: &str) -> io::Result<PathBuf> {
        let bytes = folio.asset(asset)?;
        let name = Path::new(asset).file_name().expect("validated asset path");
        if !self.owned {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                fs::DirBuilder::new().mode(0o700).create(&self.directory)?;
            }
            #[cfg(not(unix))]
            fs::create_dir(&self.directory)?;
            self.owned = true;
        }
        let view = tempfile::tempdir_in(&self.directory)?;
        let path = view.path().join(name);
        fs::write(&path, bytes)?;
        let mut permissions = fs::metadata(&path)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions)?;
        let _ = view.keep();
        Ok(path)
    }

    pub(crate) fn clean(&mut self) {
        if self.owned && fs::remove_dir_all(&self.directory).is_ok() {
            self.owned = false;
        }
    }
}

impl Drop for AssetCopies {
    fn drop(&mut self) {
        self.clean();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{open_workspace, update};
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn opening_external_asset_copies_only_the_selected_file(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Contract.folio");
        Folio::create_with_assets(
            &path,
            "An agreement",
            &[
                ("assets/a/selected.csv".into(), b"item,price\n".to_vec()),
                ("assets/unopened.bin".into(), vec![1, 2, 3]),
            ],
        )
        .unwrap();
        let (window, workspace) = open_workspace(cx, &temp.path().join("data"));
        let copies = AssetCopies::new(temp.path());
        let directory = copies.directory.clone();
        cx.update(|cx| cx.set_global(copies));
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.open_package_asset(&path, "assets/a/selected.csv", window, cx);
        });
        let mut views = fs::read_dir(&directory).unwrap();
        let view = views.next().unwrap().unwrap().path();
        assert!(views.next().is_none());
        let mut entries = fs::read_dir(&view).unwrap();
        let selected = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        assert_eq!(selected.file_name().unwrap(), "selected.csv");
        assert_eq!(fs::read(&selected).unwrap(), b"item,price\n");
        assert!(fs::metadata(selected).unwrap().permissions().readonly());
        cx.update(|cx| cx.global_mut::<AssetCopies>().clean());
        assert!(!directory.exists());
    }
}
