//! Manifest text, in TOML or in the native format: what a manifest's syntax says, apart from what
//! batfiles accepts. Machine-local `data.toml` is read here too, as a manifest's `[data]` is, and so
//! are clone lists, as native records are.
//!
//! Callers supply the text and get a [`Document`], which keeps what was written, where, and with
//! which comments. A manifest's can be written as text again, in either format. This package touches
//! no files and prints nothing; the `batfiles` package owns the manifest's types, their validation,
//! and error reporting.

pub mod depth;
mod document;
mod lines;
mod native;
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
pub use write::{Format, WriteError, dotted_key};
