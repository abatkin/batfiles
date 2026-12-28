//! Manifest text: what a manifest's syntax says, apart from what batfiles accepts.
//!
//! Callers supply the text. This package touches no files and prints nothing; the `batfiles`
//! package owns the manifest's types, their validation, and error reporting.

use serde::de::DeserializeOwned;

/// Read the text of a `batfiles.toml` as a `T`. An error is the parser's own, which displays the
/// line and column in `text` and quotes the line.
pub fn from_toml<T: DeserializeOwned>(text: &str) -> Result<T, toml::de::Error> {
    toml::from_str(text)
}
