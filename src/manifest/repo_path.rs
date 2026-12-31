//! Parse local and remote repository paths for resolution by
//! [`RunContext`](crate::run::context::RunContext). Path validation belongs to
//! [`manifest::check`](crate::manifest::check).

use std::fmt;

use serde::Deserialize;
use thiserror::Error;

use crate::manifest::item::{ItemId, ItemIdError};

/// The character that introduces a remote reference, reserved at the start of a
/// repository path and ordinary anywhere else in one.
pub(crate) const REMOTE_PREFIX: char = '@';

/// A path in the declaring repository, or in a named remote as `@remote/path`.
///
/// Remote IDs are validated during parsing; path rules and remote declarations are checked by
/// the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct RepoPath {
    /// The remote whose materialization the path is read from, or `None` for
    /// the repository that declared it.
    remote: Option<ItemId>,
    /// The path within that tree, as written and otherwise unexamined.
    path: String,
}

impl RepoPath {
    /// A path within the repository that declared it.
    pub fn local(path: String) -> Self {
        Self { remote: None, path }
    }

    /// The remote this path is read from, or `None` for the declaring repository.
    pub fn remote(&self) -> Option<&ItemId> {
        self.remote.as_ref()
    }

    /// Return the unvalidated path within its tree. [`manifest::check`](crate::manifest::check)
    /// validates allowed paths.
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl TryFrom<String> for RepoPath {
    type Error = RepoPathError;

    fn try_from(written: String) -> Result<Self, Self::Error> {
        let Some(reference) = written.strip_prefix(REMOTE_PREFIX) else {
            return Ok(Self::local(written));
        };
        let (id, path) = reference.split_once('/').unwrap_or((reference, ""));
        if id.is_empty() {
            return Err(RepoPathError::RemoteUnnamed { candidate: written });
        }
        Ok(Self {
            remote: Some(ItemId::try_from(id.to_owned())?),
            path: path.to_owned(),
        })
    }
}

/// The path as a manifest writes it.
impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.remote {
            None => f.write_str(&self.path),
            Some(id) if self.path.is_empty() => write!(f, "{REMOTE_PREFIX}{id}"),
            Some(id) => write!(f, "{REMOTE_PREFIX}{id}/{}", self.path),
        }
    }
}

/// Repository-path parse failures. Manifest validation applies additional path and declaration
/// rules.
#[derive(Debug, Error)]
pub(crate) enum RepoPathError {
    #[error("`{candidate}` names no remote; write `@<remote>/<path>`")]
    RemoteUnnamed { candidate: String },

    #[error(transparent)]
    RemoteId(#[from] ItemIdError),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(written: &str) -> Result<RepoPath, RepoPathError> {
        RepoPath::try_from(written.to_owned())
    }

    fn parsed(written: &str) -> RepoPath {
        read(written).unwrap_or_else(|error| panic!("{error}"))
    }

    fn refused(written: &str) -> String {
        read(written)
            .expect_err("expected the path to be refused")
            .to_string()
    }

    fn remote(id: &str) -> ItemId {
        ItemId::try_from(id.to_owned()).expect("valid ID")
    }

    #[test]
    fn only_a_leading_at_sign_names_a_remote() {
        for (written, named, path) in [
            ("files/zshrc", None, "files/zshrc"),
            ("files/@work/zshrc", None, "files/@work/zshrc"),
            ("@core/files/zshrc", Some("core"), "files/zshrc"),
            // Manifest validation decides whether an empty remote path can name the whole
            // materialization.
            ("@core", Some("core"), ""),
        ] {
            let source = parsed(written);
            assert_eq!(source.remote(), named.map(remote).as_ref(), "{written}");
            assert_eq!(source.path(), path);
            assert_eq!(source.to_string(), written);
        }
    }

    #[test]
    fn a_reference_naming_no_remote_is_refused() {
        for candidate in ["@", "@/files/zshrc"] {
            let message = refused(candidate);
            assert!(message.contains("names no remote"), "{message}");
        }
    }

    #[test]
    fn a_remote_is_named_by_an_id() {
        let message = refused("@core.old/files/zshrc");
        assert!(message.contains("`core.old`"), "{message}");
        assert!(message.contains("not a valid ID"), "{message}");
    }
}
