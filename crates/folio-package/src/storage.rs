use std::fs::{self, File, Metadata};
use std::io;
use std::path::Path;

use publish::{FileIdentity, Publish, Publisher};

use crate::{PackageError, Publication};

pub(super) fn validate_path(path: &str) -> io::Result<()> {
    if path.len() > 1024 {
        return Err(invalid_path(path));
    }
    for (depth, name) in path.split('/').enumerate() {
        if depth >= 32
            || name.is_empty()
            || name.len() > 255
            || name.ends_with(['.', ' '])
            || name
                .bytes()
                .any(|byte| byte.is_ascii_control() || b"<>:\"|?*\\".contains(&byte))
            || reserved_name(name)
        {
            return Err(invalid_path(path));
        }
    }
    Ok(())
}

// Reject names that Windows interprets as devices even with an extension.
fn reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap().trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn invalid_path(path: &str) -> io::Error {
    PackageError::InvalidPath(path.into()).into()
}

pub(super) fn invalid_document(path: &Path) -> io::Error {
    PackageError::UnsupportedDocument(path.to_owned()).into()
}

pub(super) fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

pub(super) fn require_extension(path: &Path, expected: &str) -> io::Result<()> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
    {
        return Ok(());
    }
    Err(PackageError::Extension {
        path: path.to_owned(),
        expected: expected.into(),
    }
    .into())
}

pub(super) fn metadata(path: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path).map_err(|error| PackageError::FileMetadata {
        path: path.to_owned(),
        error,
    })?;
    let is_link = metadata.is_symlink();
    #[cfg(windows)]
    let is_link = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        is_link || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    if is_link {
        return Err(PackageError::LinkPath(path.to_owned()).into());
    }
    Ok(metadata)
}

pub(super) fn require_file(path: &Path) -> io::Result<()> {
    if metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(PackageError::ExpectedRegularFile(path.to_owned()).into())
    }
}

pub(super) fn atomic_publish(
    publisher: Publisher<'_>,
    out: &Path,
    replace: bool,
    expected: Option<FileIdentity>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<Publication> {
    match metadata(out) {
        Ok(_) if !replace => return Err(io::ErrorKind::AlreadyExists.into()),
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(invalid_document(out)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let actual = FileIdentity::read(out)?;
    if let Some(expected) = expected
        && actual != Some(expected)
    {
        return Err(PackageError::ChangedOnDisk.into());
    }
    let guard = if replace { expected.or(actual) } else { None };
    match publisher.write(out, guard.as_ref(), write)? {
        Publish::Changed { draft, .. } => {
            draft.retire()?;
            if replace {
                Err(PackageError::ChangedOnDisk.into())
            } else {
                Err(io::ErrorKind::AlreadyExists.into())
            }
        }
        Publish::Written {
            identity,
            conflict,
            cleanup_error,
        } => Ok(Publication {
            stamp: identity,
            conflict,
            cleanup_error,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        process::{Command, Stdio},
    };

    const CHILD: &str = "FOLIO_T122_STORAGE_CHILD";
    const ROOT: &str = "FOLIO_T122_STORAGE_ROOT";

    pub(super) fn checkpoint(step: &str) {
        if std::env::var(CHILD).as_deref() == Ok(step) {
            println!("{step}");
            // The parent either kills us here or completes the competing rename.
            let mut line = String::new();
            assert_ne!(io::stdin().read_line(&mut line).unwrap(), 0);
        }
    }

    fn phase(point: publish::Checkpoint) {
        match point {
            publish::Checkpoint::Check => checkpoint("data-synced"),
            publish::Checkpoint::DirectorySync => checkpoint("published"),
            publish::Checkpoint::Finished => checkpoint("directory-synced"),
            _ => {}
        }
    }

    #[test]
    #[ignore = "child process for save qualification"]
    fn storage_child() {
        let root = std::env::var_os(ROOT).unwrap();
        let root = Path::new(&root).canonicalize().unwrap();
        assert!(root.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        assert!(root.join("only-for-this-test").is_file());
        match std::env::var(CHILD).unwrap().as_str() {
            "replace" => {
                fs::rename(root.join("Outside.folio"), root.join("Document.folio")).unwrap();
            }
            "partial" => {
                Publisher::default()
                    .replace(&root.join("Recovery.json"), |file| {
                        file.write_all(b"{\"source\":")?;
                        checkpoint("partial");
                        unreachable!()
                    })
                    .unwrap();
            }
            step => {
                let expected_conflict = step == "data-synced" && root.join("compete").exists();
                let result = publish::with_checkpoints(phase, || {
                    if root.join("Recovery.json").exists() {
                        crate::write_file(
                            &root.join("Recovery.json"),
                            b"{\"source\":\"new\\r\\n\"}",
                        )
                    } else {
                        crate::Folio::open(&root.join("Document.folio"))
                            .unwrap()
                            .write_main_text(b"updated\n")
                    }
                });
                if expected_conflict {
                    assert!(matches!(
                        result
                            .unwrap_err()
                            .get_ref()
                            .and_then(|error| error.downcast_ref()),
                        Some(PackageError::ChangedOnDisk)
                    ));
                } else {
                    result.unwrap();
                }
            }
        }
    }

    fn child(root: &Path, mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "storage::tests::storage_child",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD, mode)
            .env(ROOT, root);
        command
    }

    fn at_checkpoint(
        root: &Path,
        step: &str,
    ) -> (std::process::Child, BufReader<std::process::ChildStdout>) {
        let mut worker = child(root, step)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(worker.stdout.take().unwrap());
        assert!(
            (&mut stdout)
                .lines()
                .any(|line| line.unwrap().ends_with(step)),
            "{step}"
        );
        (worker, stdout)
    }

    #[test]
    fn killed_publications_leave_complete_package_and_recovery_generations() {
        for recovery in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            fs::write(temp.path().join("only-for-this-test"), "").unwrap();
            let path = temp.path().join(if recovery {
                "Recovery.json"
            } else {
                "Document.folio"
            });
            let (old, new) = if recovery {
                (
                    br#"{"source":"old\r\n"}"#.to_vec(),
                    br#"{"source":"new\r\n"}"#.to_vec(),
                )
            } else {
                let mut folio = crate::Folio::create(&path, "original").unwrap();
                let old = fs::read(&path).unwrap();
                folio.write_main_text(b"updated\n").unwrap();
                (old, fs::read(&path).unwrap())
            };
            let phases = if recovery {
                &["partial", "data-synced", "published", "directory-synced"][..]
            } else {
                &["data-synced", "published", "directory-synced"][..]
            };
            for step in phases {
                crate::write_file(&path, &old).unwrap();
                let (mut worker, _stdout) = at_checkpoint(temp.path(), step);
                worker.kill().unwrap();
                let status = worker.wait().unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt as _;
                    assert_eq!(status.signal(), Some(9));
                }
                assert!(!status.success());
                let before_publish = matches!(*step, "partial" | "data-synced");
                assert_eq!(
                    fs::read(&path).unwrap(),
                    if before_publish { &old } else { &new }.as_slice()
                );
                if !recovery {
                    assert_eq!(
                        crate::Folio::open(&path).unwrap().main_text().unwrap(),
                        if before_publish {
                            "original"
                        } else {
                            "updated\n"
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn another_process_can_replace_the_archive_after_its_data_sync() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("only-for-this-test"), "").unwrap();
        fs::write(root.join("compete"), "").unwrap();
        let path = root.join("Document.folio");
        let outside = root.join("Outside.folio");
        crate::Folio::create(&path, "original").unwrap();
        crate::Folio::create(&outside, "external").unwrap();
        let external = fs::read(&outside).unwrap();
        File::options()
            .write(true)
            .open(&outside)
            .unwrap()
            .set_modified(fs::metadata(&path).unwrap().modified().unwrap())
            .unwrap();
        assert_eq!(external.len() as u64, fs::metadata(&path).unwrap().len());
        let (mut writer, _stdout) = at_checkpoint(root, "data-synced");
        assert!(child(root, "replace").output().unwrap().status.success());
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(b"continue\n")
            .unwrap();
        assert!(writer.wait().unwrap().success());
        assert_eq!(fs::read(&path).unwrap(), external);
        assert_eq!(
            crate::Folio::open(&path).unwrap().main_text().unwrap(),
            "external"
        );
    }

    #[test]
    fn interrupted_write_keeps_previous_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Document.folio");
        Publisher::default()
            .replace(&path, |file| file.write_all(b"original"))
            .unwrap();
        let result = Publisher::default().replace(&path, |file| {
            file.write_all(b"partial replacement")?;
            Err(io::ErrorKind::Interrupted.into())
        });
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::Interrupted));
        assert_eq!(fs::read(path).unwrap(), b"original");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_change_during_save_prevents_the_stale_replacement_from_being_published() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Document.txt");
        fs::write(&path, b"original").unwrap();
        let expected = FileIdentity::read(&path).unwrap();
        let result = atomic_publish(Publisher::default(), &path, true, expected, |file| {
            file.write_all(b"unsaved editor revision")?;
            fs::write(&path, b"outside revision")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"outside revision");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}
