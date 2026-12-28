//! Manifest text: what a manifest's syntax says, apart from what batfiles accepts.
//!
//! Callers supply the text and get a [`Document`], which keeps what was written, where, and with
//! which comments. This package touches no files and prints nothing; the `batfiles` package owns
//! the manifest's types, their validation, and error reporting.

mod credentials;
mod document;
mod path;
mod read;
mod toml;

pub use document::{Comments, Data, Document, Entry, Kind, Line, List, Table, Value};
pub use path::{FieldPath, Part, Step};
pub use read::ReadError;
pub use toml::{SyntaxError, line_may_hold_credentials};
