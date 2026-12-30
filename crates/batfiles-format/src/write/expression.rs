//! The comments of an `edit-config` expression, which the native format may have to write above the
//! assignment.

use super::quote;
use crate::native::refused_character;

/// `expression` without its comments that `is_taken` accepts, or the space before one, and those
/// comments as a manifest writes them.
pub(super) fn without_comments(
    expression: &str,
    is_taken: impl Fn(&str) -> bool,
) -> (String, Vec<String>) {
    let mut kept = String::new();
    let mut comments = Vec::new();
    let mut quote = None;
    let mut rest = expression;
    while let Some(character) = rest.chars().next() {
        if quote.is_none() && rest.starts_with("//") {
            let line = rest.split('\n').next().unwrap_or(rest);
            let comment = line.strip_suffix('\r').unwrap_or(line);
            rest = &rest[comment.len()..];
            if is_taken(comment) {
                kept.truncate(kept.trim_end_matches([' ', '\t']).len());
                comments.push(as_line(comment));
            } else {
                kept.push_str(comment);
            }
            continue;
        }
        let mut length = character.len_utf8();
        match quote {
            Some(_) if character == '\\' => {
                length += rest[1..].chars().next().map_or(0, char::len_utf8);
            }
            Some(open) if character == open => quote = None,
            None if ['"', '\''].contains(&character) => quote = Some(character),
            _ => {}
        }
        kept.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    (kept.trim().to_owned(), comments)
}

/// Whether `comment` cannot be inside `${...}` in a native manifest: a `}` would end it there, and
/// no manifest holds a control character as it is.
pub(super) fn is_unwritable(comment: &str) -> bool {
    comment.contains('}') || refused_character(comment).is_some()
}

/// `comment`, which starts with `//`, as a manifest has it, with the escape that a string would have
/// for each character a manifest cannot hold.
fn as_line(comment: &str) -> String {
    let text = comment[2..].trim_end().chars();
    let text = text.map(|character| match character {
        character if character.is_ascii_control() && character != '\t' => {
            quote::escaped(character, false)
        }
        character => character.to_string(),
    });
    format!("#{}", text.collect::<String>())
}
