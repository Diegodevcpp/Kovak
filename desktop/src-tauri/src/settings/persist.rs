//! Atomic replacement with a bounded retry window for Windows file scanners.
//! The same synced temporary file is retained across attempts. A caller may
//! veto replacement when the destination changed while the file was staged.

use anyhow::{Context, Result, ensure};
use std::{fs, io, path::Path, time::Duration};
use tempfile::NamedTempFile;

const DELAYS_MS: [u64; 8] = [5, 10, 20, 40, 80, 100, 100, 100];

fn stage(path: &Path, data: &[u8]) -> Result<NamedTempFile> {
    use io::Write;
    let parent = path
        .parent()
        .context("Destination has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    replace(
        stage(path, data)?,
        path,
        || Ok(()),
        |file| file.persist(path),
        std::thread::sleep,
    )
}

pub(crate) fn write_if_unchanged(path: &Path, data: &[u8], before: &str) -> Result<()> {
    replace(
        stage(path, data)?,
        path,
        || {
            ensure!(
                super::read_optional(path)? == before,
                "File changed while saving {}; reload settings and try again",
                path.display()
            );
            Ok(())
        },
        |file| file.persist(path),
        std::thread::sleep,
    )
}

fn retryable(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
        || cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

fn replace(
    mut file: NamedTempFile,
    path: &Path,
    mut check: impl FnMut() -> Result<()>,
    mut persist: impl FnMut(NamedTempFile) -> std::result::Result<fs::File, tempfile::PersistError>,
    mut pause: impl FnMut(Duration),
) -> Result<()> {
    for attempt in 0..=DELAYS_MS.len() {
        check()?;
        match persist(file) {
            Ok(_) => return Ok(()),
            Err(failure) => {
                if attempt == DELAYS_MS.len() || !retryable(&failure.error) {
                    return Err(failure.error)
                        .with_context(|| format!("Replacing {}", path.display()));
                }
                file = failure.file;
                pause(Duration::from_millis(DELAYS_MS[attempt]));
            }
        }
    }
    unreachable!("each final attempt returns")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_lock_reuses_one_synced_file_and_keeps_destination_until_success() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("settings.ini");
        fs::write(&dest, b"before").unwrap();
        let file = stage(&dest, b"after").unwrap();
        let staged = file.path().to_owned();
        let (mut attempts, mut waits, mut checks) = (0, Vec::new(), 0);
        replace(
            file,
            &dest,
            || {
                checks += 1;
                Ok(())
            },
            |file| {
                assert_eq!(file.path(), staged);
                assert_eq!(fs::read(&dest).unwrap(), b"before");
                assert_eq!(fs::read(file.path()).unwrap(), b"after");
                attempts += 1;
                if attempts <= 3 {
                    Err(tempfile::PersistError {
                        file,
                        error: io::ErrorKind::PermissionDenied.into(),
                    })
                } else {
                    file.persist(&dest)
                }
            },
            |delay| waits.push(delay.as_millis()),
        )
        .unwrap();
        assert_eq!((attempts, checks), (4, 4));
        assert_eq!(waits, [5, 10, 20]);
        assert_eq!(fs::read(&dest).unwrap(), b"after");
        assert!(!staged.exists());
    }

    #[test]
    fn terminal_errors_and_exhaustion_preserve_destination_and_remove_temp() {
        for (kind, expected) in [
            (io::ErrorKind::PermissionDenied, 9),
            (io::ErrorKind::StorageFull, 1),
            (io::ErrorKind::InvalidInput, 1),
        ] {
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("bindings.ini");
            fs::write(&dest, b"before").unwrap();
            let file = stage(&dest, b"after").unwrap();
            let staged = file.path().to_owned();
            let (mut attempts, mut waited) = (0, 0);
            let error = replace(
                file,
                &dest,
                || Ok(()),
                |file| {
                    attempts += 1;
                    Err(tempfile::PersistError {
                        file,
                        error: kind.into(),
                    })
                },
                |delay| waited += delay.as_millis(),
            )
            .unwrap_err();
            assert_eq!(error.downcast_ref::<io::Error>().unwrap().kind(), kind);
            assert_eq!(attempts, expected);
            assert!(waited <= 455);
            assert_eq!(fs::read(&dest).unwrap(), b"before");
            assert!(!staged.exists());
        }
    }

    #[test]
    fn external_edit_during_backoff_cancels_replacement() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("bindings.ini");
        fs::write(&dest, b"before").unwrap();
        let file = stage(&dest, b"after").unwrap();
        let staged = file.path().to_owned();
        let mut attempts = 0;
        let error = replace(
            file,
            &dest,
            || {
                ensure!(fs::read(&dest)? == b"before", "edited externally");
                Ok(())
            },
            |file| {
                attempts += 1;
                Err(tempfile::PersistError {
                    file,
                    error: io::ErrorKind::PermissionDenied.into(),
                })
            },
            |_| fs::write(&dest, b"external").unwrap(),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "edited externally");
        assert_eq!(attempts, 1);
        assert_eq!(fs::read(&dest).unwrap(), b"external");
        assert!(!staged.exists());
    }

    #[test]
    fn guarded_write_refuses_an_already_changed_file() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("settings.ini");
        fs::write(&dest, b"external").unwrap();
        assert!(write_if_unchanged(&dest, b"after", "before").is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"external");
        write_if_unchanged(&dest, b"after", "external").unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"after");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn real_windows_sharing_lock_is_retried_without_losing_the_original() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("settings.ini");
        fs::write(&dest, b"before").unwrap();
        let mut lock = Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&dest)
                .unwrap(),
        );
        let mut attempts = 0;
        replace(
            stage(&dest, b"after").unwrap(),
            &dest,
            || Ok(()),
            |file| {
                attempts += 1;
                file.persist(&dest)
            },
            |_| {
                lock.take();
            },
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(fs::read(&dest).unwrap(), b"after");
    }
}
