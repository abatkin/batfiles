//! Read TOML documents, atomically replace them through owned temporary files,
//! and remove them. A manifest's text is read and replaced here too.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::Error;
use crate::filesystem::paths;

/// Read one document's text, for a caller that parses it. A missing file is an error.
pub(crate) fn read_text(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path).map_err(Error::reading(path))
}

/// Read and parse one document. A missing file is an error.
pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Result<T, Error> {
    let text = read_text(path)?;
    toml::from_str(&text).map_err(|source| Error::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Read and parse a document, returning `T::default()` if the file is missing.
pub(crate) fn read_or_default<T: DeserializeOwned + Default>(path: &Path) -> Result<T, Error> {
    match read(path) {
        Err(error) if error.is_not_found() => Ok(T::default()),
        other => other,
    }
}

/// Serialize and atomically replace a document, creating missing parents.
/// Existing permissions are applied before writing content. Cleanup is
/// best-effort; no fsync or lock is used.
pub(crate) fn write<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), Error> {
    let text = toml::to_string(value).map_err(|source| Error::Serialize {
        path: path.to_path_buf(),
        source,
    })?;
    write_text(path, &text)
}

/// [`write`] for a document its owner has already rendered as `text`.
pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), Error> {
    replace(path, text, Access::PreserveIfAvailable)
}

/// [`write_text`] for a document only its owner may read: on Unix the replacement is mode
/// `0600` from the moment it is created, whatever the umask or the permissions of the document
/// it replaces. Elsewhere it takes its directory's default access, as [`write_text`]'s new
/// documents do.
pub(crate) fn write_private_text(path: &Path, text: &str) -> Result<(), Error> {
    replace(path, text, Access::OwnerOnly)
}

/// Atomically replace the document that is at `path`, which batfiles need not own, with `text`.
/// `before_rename` runs once the replacement is written, readable on Unix only by its owner. Then
/// the replacement takes the ordinary permissions the document has by now, and is renamed over it.
/// If any of that fails, or the document is no longer a regular file, what is there is left alone.
pub(crate) fn replace_text(
    path: &Path,
    text: &str,
    before_rename: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let (temp, access) = (temp_path(path), Access::RequireExisting);
    publish(&temp, path, text.as_bytes(), access, before_rename)
}

/// Who may read a replacement document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// The replaced document's permissions, or the umask's for a new one.
    PreserveIfAvailable,
    /// Only the owner, on Unix, until the rename. Then the ordinary permissions the replaced document
    /// has at that point, which must be there to read.
    RequireExisting,
    /// Only the owner, on Unix.
    OwnerOnly,
}

/// Atomically replace `path` with `text`, readable as `access` says, creating missing parents.
fn replace(path: &Path, text: &str, access: Access) -> Result<(), Error> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(Error::writing(path))?;
    }

    // The temporary file is a sibling so the rename stays within one filesystem.
    let temp = temp_path(path);
    publish(&temp, path, text.as_bytes(), access, || Ok(()))
}

/// Remove a document. A missing one is already removed.
pub(crate) fn remove(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Error::Write {
            path: path.to_path_buf(),
            source: error,
        }),
        _ => Ok(()),
    }
}

/// Write through an exclusively created temporary file and, if `before_rename` then succeeds, rename
/// it over `dest`. On failure, remove only the temporary file created by this call.
fn publish(
    temp: &Path,
    dest: &Path,
    bytes: &[u8],
    access: Access,
    before_rename: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let write_error = Error::writing(dest);
    let finish = |mut file: fs::File| {
        file.write_all(bytes).map_err(write_error)?;
        before_rename()?;
        if access == Access::RequireExisting {
            // Read as late as possible, so that a change made since the file was staged is kept.
            let existing = fs::symlink_metadata(dest).map_err(write_error)?;
            // A symlink's own mode is no guide to who may read the document.
            if !existing.is_file() {
                return Err(write_error(io::Error::other(
                    "it is no longer a regular file",
                )));
            }
            file.set_permissions(paths::ordinary_permissions(&existing))
                .map_err(write_error)?;
        }
        drop(file);
        fs::rename(temp, dest).map_err(write_error)
    };
    let result = finish(create_guarded(temp, dest, access).map_err(write_error)?);
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// Exclusively create `temp`. [`Access::PreserveIfAvailable`] applies existing destination
/// permissions before returning its empty handle, and new documents retain the process umask.
/// Otherwise it is created as `0600` on Unix, narrowed further by the umask.
/// Permission failures remove the newly created file; occupied paths are untouched.
fn create_guarded(temp: &Path, dest: &Path, access: Access) -> io::Result<fs::File> {
    let permissions = match access {
        Access::PreserveIfAvailable => fs::metadata(dest).ok(),
        Access::RequireExisting | Access::OwnerOnly => None,
    }
    .map(|metadata| metadata.permissions());
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if access != Access::PreserveIfAvailable {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(temp)?;
    if let Some(permissions) = permissions
        && let Err(error) = file.set_permissions(permissions)
    {
        drop(file);
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(file)
}

/// Choose a hidden sibling name using the process ID and a local counter.
/// Exclusive creation detects collisions with files from other invocations.
fn temp_path(dest: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let name = dest.file_name().unwrap_or_else(|| OsStr::new("document"));
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    dest.with_file_name(format!(
        ".{}.{}.{unique}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    type Doc = BTreeMap<String, String>;

    fn doc(pairs: [(&str, &str); 1]) -> Doc {
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    #[test]
    fn a_document_survives_a_write_and_read_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("disabled.toml");

        write(&path, &doc([("editor", "nvim")])).expect("write should succeed");
        assert_eq!(read::<Doc>(&path).expect("read"), doc([("editor", "nvim")]));
    }

    #[test]
    fn writing_creates_missing_parent_directories() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested/deeper/disabled.toml");

        write(&path, &doc([("editor", "nvim")])).expect("write should create the directories");
        assert!(path.is_file());
    }

    #[test]
    fn writing_replaces_the_previous_document_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("disabled.toml");

        write(&path, &doc([("editor", "nvim")])).expect("first write");
        write(&path, &doc([("editor", "emacs")])).expect("second write");

        assert_eq!(
            read::<Doc>(&path).expect("read"),
            doc([("editor", "emacs")])
        );
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(leftovers, [OsStr::new("disabled.toml")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_private_document_is_owner_only_new_or_replacing_a_readable_one() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("dynamic-vars.toml");
        let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;

        write_private_text(&path, "a = 'b'\n").expect("a new private document");
        assert_eq!(mode(&path), 0o600);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("made readable");
        write_private_text(&path, "a = 'c'\n").expect("a replacement");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read_to_string(&path).expect("read"), "a = 'c'\n");
    }

    #[test]
    fn a_missing_file_is_reported_as_not_found() {
        let dir = tempfile::tempdir().expect("temp dir");
        let error = read::<Doc>(&dir.path().join("absent.toml")).expect_err("should fail");
        assert!(error.is_not_found());
        assert!(error.to_string().contains("absent.toml"));
    }

    #[test]
    fn read_or_default_only_falls_back_for_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(
            read_or_default::<Doc>(&dir.path().join("absent.toml")).expect("absent is empty"),
            Doc::new()
        );

        let malformed = dir.path().join("broken.toml");
        fs::write(&malformed, "editor = \n").expect("fixture");
        assert!(read_or_default::<Doc>(&malformed).is_err());
    }

    #[test]
    fn a_malformed_document_names_the_file_and_the_location() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("broken.toml");
        fs::write(&path, "editor = 3\n").expect("fixture");

        let error = read::<Doc>(&path).expect_err("should fail");
        assert!(!error.is_not_found());
        let message = error.to_string();
        assert!(message.contains("broken.toml"), "{message}");
        assert!(message.contains("line 1"), "{message}");
    }

    #[test]
    fn a_failed_write_leaves_the_destination_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A directory in place of the file: the rename fails, and the original
        // must survive untouched.
        let path = dir.path().join("occupied.toml");
        fs::create_dir(&path).expect("fixture");

        assert!(write(&path, &doc([("editor", "nvim")])).is_err());
        assert!(path.is_dir());
        let leftovers = fs::read_dir(dir.path()).expect("read dir").count();
        assert_eq!(leftovers, 1, "the temporary file should have been removed");
    }

    #[test]
    fn a_document_whose_permissions_cannot_be_read_is_not_replaced() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("batfiles.conf");

        assert!(replace_text(&path, "[vars]\n", || Ok(())).is_err());
        let leftovers = fs::read_dir(dir.path()).expect("read dir").count();
        assert_eq!(leftovers, 0, "nothing should have been left");
    }

    /// Why publishing at `dest` through `temp` fails.
    fn refused_publish(temp: &Path, dest: &Path) -> io::ErrorKind {
        let access = Access::PreserveIfAvailable;
        match publish(temp, dest, b"replacement", access, || Ok(())) {
            Err(Error::Write { source, .. }) => source.kind(),
            other => panic!("not a failed write: {other:?}"),
        }
    }

    #[test]
    fn an_existing_temporary_file_is_neither_truncated_nor_removed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let dest = dir.path().join("disabled.toml");
        let temp = temp_path(&dest);
        fs::write(&dest, "original").expect("destination");
        fs::write(&temp, "someone else's file").expect("occupied temporary path");

        assert_eq!(refused_publish(&temp, &dest), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(&temp).expect("temporary file"),
            "someone else's file"
        );
        assert_eq!(fs::read_to_string(&dest).expect("destination"), "original");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_at_the_temporary_path_and_its_target_are_preserved() {
        let dir = tempfile::tempdir().expect("temp dir");
        let dest = dir.path().join("disabled.toml");
        let temp = temp_path(&dest);
        let target = dir.path().join("other");
        fs::write(&dest, "original").expect("destination");
        fs::write(&target, "other content").expect("target");
        std::os::unix::fs::symlink(&target, &temp).expect("symlink");

        assert_eq!(refused_publish(&temp, &dest), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_link(&temp).expect("symlink remains"), target);
        assert_eq!(
            fs::read_to_string(&target).expect("target"),
            "other content"
        );
        assert_eq!(fs::read_to_string(&dest).expect("destination"), "original");
    }

    /// Tests for Unix permission preservation.
    #[cfg(unix)]
    mod permissions {
        use super::*;
        use std::os::unix::fs::PermissionsExt as _;

        fn mode_of(path: &Path) -> u32 {
            fs::metadata(path).expect("metadata").permissions().mode() & 0o777
        }

        #[test]
        fn a_replacement_keeps_the_permissions_of_what_it_replaced() {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("disabled.toml");
            fs::write(&path, "editor = \"nvim\"\n").expect("fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("restrict");

            write(&path, &doc([("editor", "emacs")])).expect("write");

            assert_eq!(mode_of(&path), 0o600);
        }

        #[test]
        fn a_mode_changed_before_the_rename_is_kept_and_nothing_wider_is_staged() {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("batfiles.conf");
            for (before, after) in [(0o644, 0o600), (0o600, 0o644), (0o644, 0o4755)] {
                fs::write(&path, "[vars]\n").expect("fixture");
                fs::set_permissions(&path, fs::Permissions::from_mode(before)).expect("a mode");

                replace_text(&path, "[sections]\n", || {
                    for entry in fs::read_dir(dir.path()).expect("read dir") {
                        let staged = entry.expect("entry").path();
                        if staged != path {
                            assert_eq!(mode_of(&staged), 0o600, "{}", staged.display());
                        }
                    }
                    fs::set_permissions(&path, fs::Permissions::from_mode(after)).expect("chmod");
                    Ok(())
                })
                .expect("a replacement");

                let mode = fs::metadata(&path).expect("metadata").permissions().mode();
                assert_eq!(mode & 0o7777, after & 0o777);
                assert_eq!(fs::read_to_string(&path).expect("read"), "[sections]\n");
                assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 1);
            }
        }

        /// A symlink has a mode of its own, `0777` on Linux, which must not reach the replacement.
        #[test]
        fn a_symlink_put_in_place_before_the_rename_is_left_alone() {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("batfiles.conf");
            let target = dir.path().join("shared.conf");
            fs::write(&path, "[vars]\n").expect("fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("restrict");

            let error = replace_text(&path, "[sections]\n", || {
                fs::rename(&path, &target).expect("moved away");
                std::os::unix::fs::symlink(&target, &path).expect("symlink");
                Ok(())
            })
            .expect_err("no longer a file");

            let message = error.to_string();
            assert!(message.contains("no longer a regular file"), "{message}");
            assert_eq!(fs::read_link(&path).expect("symlink remains"), target);
            assert_eq!(fs::read_to_string(&target).expect("target"), "[vars]\n");
            assert_eq!(mode_of(&target), 0o600);
            assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 2);
        }

        #[test]
        fn the_temporary_file_is_narrowed_before_it_can_hold_content() {
            let dir = tempfile::tempdir().expect("temp dir");
            let dest = dir.path().join("disabled.toml");
            fs::write(&dest, "editor = \"nvim\"\n").expect("fixture");
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o600)).expect("restrict");

            let temp = temp_path(&dest);
            let file = create_guarded(&temp, &dest, Access::PreserveIfAvailable).expect("create");

            assert_eq!(mode_of(&temp), 0o600);
            assert_eq!(file.metadata().expect("metadata").len(), 0);
        }

        #[test]
        fn a_temporary_file_with_no_destination_to_match_stays_at_the_umask() {
            let dir = tempfile::tempdir().expect("temp dir");
            let reference = dir.path().join("reference.toml");
            fs::write(&reference, "").expect("fixture");

            let dest = dir.path().join("disabled.toml");
            let temp = temp_path(&dest);
            create_guarded(&temp, &dest, Access::PreserveIfAvailable).expect("create");

            assert_eq!(mode_of(&temp), mode_of(&reference));
        }

        #[test]
        fn a_new_file_honors_the_umask_like_any_other_create() {
            let dir = tempfile::tempdir().expect("temp dir");
            let reference = dir.path().join("reference.toml");
            fs::write(&reference, "").expect("fixture");

            let path = dir.path().join("disabled.toml");
            write(&path, &doc([("editor", "nvim")])).expect("write");

            assert_eq!(mode_of(&path), mode_of(&reference));
        }
    }

    #[test]
    fn temporary_paths_are_hidden_siblings_that_never_repeat() {
        let dest = Path::new("/config/batfiles/disabled.toml");
        let first = temp_path(dest);
        let second = temp_path(dest);

        assert_ne!(first, second);
        assert_eq!(first.parent(), dest.parent());
        let name = first
            .file_name()
            .expect("name")
            .to_string_lossy()
            .to_string();
        assert!(name.starts_with(".disabled.toml."), "{name}");
        assert!(name.ends_with(".tmp"), "{name}");
    }
}
