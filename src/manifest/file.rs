//! A repository's manifest file. See [repository
//! layout](../../docs/repoformat.md#repository-layout).

use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::filesystem::paths;

/// The manifest's name within a repository root.
pub(crate) const FILE_NAME: &str = "batfiles.conf";

/// The manifest in `directory`, or `None` if nothing there has its name. A directory or broken
/// symlink that has it counts, so that reading it reports what is wrong.
pub(crate) fn find(directory: &Path) -> Result<Option<PathBuf>, Error> {
    let path = directory.join(FILE_NAME);
    Ok(paths::occupied(&path)?.then_some(path))
}

/// [`find`], failing with [`Error::ManifestMissing`] if `directory` has none.
pub(crate) fn require(directory: &Path) -> Result<PathBuf, Error> {
    find(directory)?.ok_or_else(|| Error::ManifestMissing {
        directory: directory.to_path_buf(),
    })
}
