//! The text of a `batfiles.conf`: what its syntax says, apart from what batfiles accepts.
//! Machine-local `data.toml` is read here too, as a manifest's `[data]` is, and so are clone lists,
//! as a manifest's records are.
//!
//! Callers supply the text and get a [`Document`], which keeps what was written, where, and with
//! which comments. A manifest's can be written as text again. This package touches no files and
//! prints nothing; the `batfiles` package owns the manifest's types, their validation, and error
//! reporting.

pub mod depth;
mod document;
mod lines;
mod manifest;
mod path;
mod read;
pub mod records;
mod syntax;
mod toml;
mod write;

pub use document::{Comments, Content, Data, Document, Entry, Line, List, Table, Value};
pub use path::{FieldPath, Part, Step};
pub use read::{Problem, ReadError};
pub use syntax::SyntaxError;
pub use write::{WriteError, dotted_key};
