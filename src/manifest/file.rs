//! A repository's manifest file: which of the two names it has, and so which format it is in. See
//! [repository layout](../../docs/repoformat.md#repository-layout).

use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::filesystem::paths;
use crate::manifest::item::ItemId;

/// The format of a manifest, which its file's name decides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ManifestFormat {
    /// `batfiles.conf`.
    Native,
    /// `batfiles.toml`. Also the default for a record read apart from any manifest.
    #[default]
    Toml,
}

impl ManifestFormat {
    /// Every format, in the order messages name their files.
    pub const ALL: [Self; 2] = [Self::Native, Self::Toml];

    /// The manifest's name within a repository root.
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Native => "batfiles.conf",
            Self::Toml => "batfiles.toml",
        }
    }

    /// The names a manifest can have, for a message about a repository that has neither.
    pub fn either_file() -> String {
        Self::ALL.map(Self::file_name).join(" or ")
    }

    /// How a message names the declaration of the remote `id`, after "the leaf's".
    pub fn remote(self, id: &ItemId) -> String {
        match self {
            Self::Native => format!("`{id}` remote"),
            Self::Toml => format!("`[remotes.{id}]`"),
        }
    }

    /// How a record sets `field` to `true`.
    pub fn enabled(self, field: &str) -> String {
        match self {
            Self::Native => format!("{field}=true"),
            Self::Toml => format!("{field} = true"),
        }
    }
}

/// The manifest file of a repository, not yet read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestFile {
    pub path: PathBuf,
    pub format: ManifestFormat,
}

impl ManifestFile {
    /// The manifest file in `directory`, or `None` if it has neither. Whatever has the name
    /// counts, a directory or broken symlink included, so that reading it reports what is wrong.
    /// Fails with [`Error::BothManifests`] if both names are taken.
    pub fn find(directory: &Path) -> Result<Option<Self>, Error> {
        let mut found = None;
        for format in ManifestFormat::ALL {
            let path = directory.join(format.file_name());
            if !paths::occupied(&path)? {
                continue;
            }
            if found.is_some() {
                return Err(Error::BothManifests {
                    directory: directory.to_path_buf(),
                });
            }
            found = Some(Self { path, format });
        }
        Ok(found)
    }

    /// [`Self::find`], failing with [`Error::ManifestMissing`] if `directory` has neither.
    pub fn require(directory: &Path) -> Result<Self, Error> {
        Self::find(directory)?.ok_or_else(|| Error::ManifestMissing {
            directory: directory.to_path_buf(),
        })
    }
}
