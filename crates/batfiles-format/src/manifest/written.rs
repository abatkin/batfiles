//! What the reader makes of text that is to be written, so that a writer needs no rules of its own
//! for when a word needs quotes. An error here is about what the text says and not about how
//! its author wrote it, so it has no advice about quotes.

use super::check_characters;
use super::quoted::{HOW_TO_QUOTE, Quoted};
use super::text::{Named, Reader};
use crate::document::Content;
use crate::records::Kind;
use crate::syntax::SyntaxError;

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

/// Whether `word`, read as `kind` says, is `content`, and why not if something is wrong in it.
pub(crate) fn is_word(
    word: &str,
    kind: Kind,
    place: Place,
    content: &Content,
) -> Result<bool, SyntaxError> {
    let text = match place {
        Place::Item => format!("[{word}]"),
        _ => word.to_owned(),
    };
    let mut reader = Reader::new(&text);
    // A word that starts with `=` would make a key of the one before it.
    let is_key =
        place == Place::Position && (word.starts_with('=') || reader.assigned_key().is_some());
    if word.is_empty() || is_key {
        return Ok(false);
    }
    check_characters(&text)?;
    let named = Named {
        name: "",
        has_key: place == Place::Attribute,
        is_scalar: false,
    };
    let value = reader.value(kind, named).map_err(without_advice)?;
    let read = match &value.content {
        Content::List(list) if place == Place::Item => match list.items.as_slice() {
            [item] => &item.content,
            _ => return Ok(false),
        },
        read => read,
    };
    Ok(reader.rest().is_empty() && read == content)
}

/// Whether a record can start with `label` and a colon.
pub(crate) fn is_label(label: &str) -> bool {
    let text = format!("{label}: ");
    let mut reader = Reader::new(&text);
    check_characters(&text).is_ok()
        && !label.starts_with(['#', '['])
        && reader.assigned_key().is_none()
        && reader.label().is_some_and(|read| read.name == label)
}

/// Whether the string `written` holds `template`, and why it cannot if something is wrong in it.
pub(crate) fn is_template(written: &str, template: &str) -> Result<bool, SyntaxError> {
    let quoted = Quoted::read(written, 0)?;
    let interpolates = quoted.interpolates().map_err(without_advice)?;
    Ok(interpolates && quoted.text == template)
}

/// Whether `written` is `${...}` around `expression` and nothing else, and why not if something is
/// wrong in it.
pub(crate) fn is_expression(written: &str, expression: &str) -> Result<bool, SyntaxError> {
    check_characters(written)?;
    let mut reader = Reader::new(written);
    let read = reader.expression().map_err(without_advice)?;
    Ok(reader.rest().is_empty() && read == expression)
}

fn without_advice(mut error: SyntaxError) -> SyntaxError {
    if let Some(message) = error.message.strip_suffix(HOW_TO_QUOTE) {
        error.message = message.to_owned();
    }
    error
}
