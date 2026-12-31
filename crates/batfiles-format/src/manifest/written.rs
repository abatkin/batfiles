//! What the reader makes of text that is to be written, so that a writer needs no rules of its own
//! for when a word needs quotes.

use super::check_characters;
use super::text::{Named, Reader};
use crate::document::Content;
use crate::records::Kind;

/// Where a word goes in a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Among the values without a key.
    Position,
    /// After a key and `=`.
    Attribute,
    /// In a list.
    Item,
}

/// Whether `word`, read as `kind` says, is `content`.
pub(crate) fn is_word(word: &str, kind: Kind, place: Place, content: &Content) -> bool {
    let text = match place {
        Place::Item => format!("[{word}]"),
        _ => word.to_owned(),
    };
    let mut reader = Reader::new(&text);
    // A word that starts with `=` would make a key of the one before it.
    let is_key =
        place == Place::Position && (word.starts_with('=') || reader.assigned_key().is_some());
    if word.is_empty() || is_key || check_characters(&text).is_err() {
        return false;
    }
    let named = Named {
        name: "",
        has_key: place == Place::Attribute,
        is_scalar: false,
    };
    let Ok(value) = reader.value(kind, named) else {
        return false;
    };
    let read = match &value.content {
        Content::List(list) if place == Place::Item => match list.items.as_slice() {
            [item] => &item.content,
            _ => return false,
        },
        read => read,
    };
    reader.rest().is_empty() && read == content
}
