//! What the native format may have to change in an `edit-config` expression: a comment moves above
//! the assignment, and a control character in a string is escaped.

use super::quote;
use crate::native::{refused_character, starts_with_refused};

/// `expression` with an escape for each character in its strings that a manifest cannot hold, and
/// without its comments that `is_taken` accepts, or the space before one. Then those comments as a
/// manifest writes them.
///
/// A character that a backslash is before stays as it is. That is no valid escape, and must not
/// become an escaped backslash.
pub(super) fn rewritten(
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
            Some(_) if starts_with_refused(rest) => {
                kept.push_str(&format!("\\u{:04X}", u32::from(character)));
                rest = &rest[length..];
                continue;
            }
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
