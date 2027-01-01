//! `fmt`: rewrite the leaf repository's manifest in its canonical form. See
//! [`docs/commands/fmt.md`](../../docs/commands/fmt.md).
//!
//! Nothing but the manifest is read, and nothing in it is evaluated or executed.

use std::path::{Path, PathBuf};

use batfiles_format::{Document, WriteError};
use thiserror::Error as ThisError;

use crate::cli::FmtArgs;
use crate::commands::Session;
use crate::error::Error;
use crate::filesystem::mode::RunMode;
use crate::filesystem::{paths, tomlfile};
use crate::manifest::diagnostic::LoadError;
use crate::manifest::file;
use crate::output::{Reporter, Verb, escape_controls, shown_path};

/// Format the manifest, or only say whether it is formatted, as `args` ask.
pub(crate) fn run(args: &FmtArgs, session: &Session<'_>) -> Result<(), Error> {
    let path = file::require(&session.repository()?)?;
    format_file(&path, args, session.reporter, Document::write)
}

/// Why a manifest was not formatted, or is not. `fmt` left the file alone.
#[derive(Debug, ThisError)]
pub(crate) enum FormatError {
    /// What `--check` fails with.
    #[error("{} is not formatted", shown_path(.path))]
    NotFormatted { path: PathBuf },

    #[error("cannot format {}: it is not a regular file", shown_path(.path))]
    NotAFile { path: PathBuf },

    #[error("cannot replace {} because it is a symlink", shown_path(.path))]
    IsSymlink { path: PathBuf },

    /// Something else wrote the manifest while it was being formatted.
    #[error(
        "cannot replace {}: it changed after batfiles read it; run the command again",
        shown_path(.path)
    )]
    Changed { path: PathBuf },

    /// The formatter failed, or its output does not stand for the manifest it was given.
    #[error(
        "could not format {}: {fault}; this is a bug in batfiles, and the file was left as it was",
        shown_path(.path)
    )]
    Bug { path: PathBuf, fault: Fault },
}

/// What is wrong with the formatter's output.
#[derive(Debug, ThisError)]
pub(crate) enum Fault {
    #[error("{}", escape_controls(.0))]
    NotWritten(String),

    #[error("the formatted text cannot be read: {}", escape_controls(.0))]
    Unreadable(String),

    #[error("the formatted text does not say the same thing")]
    MeaningChanged,

    #[error("the formatted text does not have the same comments")]
    CommentsChanged,
}

/// Format the manifest at `path` with `write`, which takes the document and the width.
fn format_file(
    path: &Path,
    args: &FmtArgs,
    reporter: &Reporter,
    write: impl Fn(&Document, usize) -> Result<String, WriteError>,
) -> Result<(), Error> {
    // Opening a FIFO would wait for a writer.
    if !paths::reaches_file(path)? {
        return Err(FormatError::NotAFile {
            path: path.to_path_buf(),
        }
        .into());
    }
    let text = tomlfile::read_text(path)?;
    let document = Document::from_manifest(&text).map_err(|error| Error::Manifest {
        path: path.to_path_buf(),
        source: Box::new(LoadError::syntax(&text, error)),
    })?;
    let formatted =
        write_verified(&document, args.width.get(), write).map_err(|fault| FormatError::Bug {
            path: path.to_path_buf(),
            fault,
        })?;

    if formatted == text {
        reporter.detail(1, &format!("unchanged {}", shown_path(path)));
        return Ok(());
    }

    if args.check {
        return Err(FormatError::NotFormatted {
            path: path.to_path_buf(),
        }
        .into());
    }
    let mode = RunMode::new(args.dry_run);
    let is_symlink = paths::is_symlink(path)?;
    if mode.writes() {
        if is_symlink {
            return Err(FormatError::IsSymlink {
                path: path.to_path_buf(),
            }
            .into());
        }
        replace(path, &text, &formatted)?;
    }
    let verb = Verb::Format.for_mode(mode);
    let note = match is_symlink {
        true => " (a symlink, which fmt will not replace)",
        false => "",
    };
    reporter.info(&format!("{verb} {}{note}", shown_path(path)));
    Ok(())
}

/// Replace the manifest at `path`, which `text` was read from, with `formatted`. Refuse if it is no
/// longer a regular file that holds `text`.
fn replace(path: &Path, text: &str, formatted: &str) -> Result<(), Error> {
    tomlfile::replace_text(path, formatted, || {
        let node = paths::symlink_metadata_if_present(path)?;
        if node.is_some_and(|node| node.is_file()) && tomlfile::read_text(path)? == text {
            return Ok(());
        }
        Err(FormatError::Changed {
            path: path.to_path_buf(),
        }
        .into())
    })
}

/// What `write` makes of `document` at `width`, once [`verify`] accepts it.
fn write_verified(
    document: &Document,
    width: usize,
    write: impl Fn(&Document, usize) -> Result<String, WriteError>,
) -> Result<String, Fault> {
    let formatted = write(document, width).map_err(|error| Fault::NotWritten(error.message))?;
    verify(document, &formatted)?;
    Ok(formatted)
}

/// Check that `formatted` says what `document` does, with the same comments.
fn verify(document: &Document, formatted: &str) -> Result<(), Fault> {
    let again =
        Document::from_manifest(formatted).map_err(|error| Fault::Unreadable(error.message))?;
    if !again.says_the_same_as(document) {
        return Err(Fault::MeaningChanged);
    }
    if again.comments() != document.comments() {
        return Err(Fault::CommentsChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Command;
    use crate::cli::testing::parse;
    use batfiles_format::FieldPath;

    /// A manifest that is not formatted, with one comment written twice.
    const MANIFEST: &str = "[vars]\n# mine\na:   1\n# mine\nb: 2\n";

    /// The error each mode gives when the formatter turns [`MANIFEST`] into `output`. Whatever it
    /// is, the file must be left as it was, with nothing beside it.
    fn refused(output: &Result<String, WriteError>) -> String {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(file::FILE_NAME);
        tomlfile::write_text(&path, MANIFEST).expect("a manifest");

        let modes: [&[&str]; 3] = [&[], &["--check"], &["--dry-run"]];
        let mut errors = modes.map(|flags| {
            let Command::Fmt(args) = parse(&[&["batfiles", "fmt"], flags].concat()).command else {
                panic!("expected fmt");
            };
            let error = format_file(&path, &args, &Reporter::new(false), |_, _| output.clone())
                .expect_err("a formatter bug");
            assert_eq!(tomlfile::read_text(&path).expect("the manifest"), MANIFEST);
            assert_eq!(paths::children_of(dir.path()).expect("names").len(), 1);
            error.to_string().replace(&shown_path(&path), "MANIFEST")
        });
        errors.sort();
        assert_eq!(errors.first(), errors.last(), "the modes disagree");
        errors[0].clone()
    }

    fn bug(fault: &str) -> String {
        format!(
            "could not format MANIFEST: {fault}; this is a bug in batfiles, and the file was left \
             as it was"
        )
    }

    #[test]
    fn a_version_saved_during_formatting_survives() {
        let saved = "[vars]\nsaved: yes\n";
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(file::FILE_NAME);
        tomlfile::write_text(&path, MANIFEST).expect("a manifest");
        let Command::Fmt(args) = parse(&["batfiles", "fmt"]).command else {
            panic!("expected fmt");
        };

        let error = format_file(&path, &args, &Reporter::new(false), |document, width| {
            tomlfile::write_text(&path, saved).expect("a save");
            document.write(width)
        })
        .expect_err("the file changed");

        assert_eq!(
            error.to_string().replace(&shown_path(&path), "MANIFEST"),
            "cannot replace MANIFEST: it changed after batfiles read it; run the command again"
        );
        assert_eq!(tomlfile::read_text(&path).expect("the manifest"), saved);
        assert_eq!(paths::children_of(dir.path()).expect("names").len(), 1);
    }

    #[test]
    fn a_change_in_meaning_is_a_bug_that_prevents_replacement() {
        assert_eq!(
            refused(&Ok("[vars]\n# mine\na: 1\n# mine\nb: 3\n".to_owned())),
            bug("the formatted text does not say the same thing")
        );
    }

    #[test]
    fn a_lost_repetition_of_a_comment_is_a_bug_that_prevents_replacement() {
        assert_eq!(
            refused(&Ok("[vars]\n# mine\na: 1\nb: 2\n".to_owned())),
            bug("the formatted text does not have the same comments")
        );
    }

    #[test]
    fn output_that_cannot_be_read_is_a_bug_that_prevents_replacement() {
        let message = refused(&Ok("[vars\n".to_owned()));
        assert!(
            message.starts_with("could not format MANIFEST: the formatted text cannot be read: "),
            "{message}"
        );
    }

    #[test]
    fn a_failure_to_write_is_a_bug_that_prevents_replacement() {
        let error = WriteError {
            path: FieldPath::default(),
            message: "only a manifest can be written".to_owned(),
        };
        assert_eq!(refused(&Err(error)), bug("only a manifest can be written"));
    }
}
