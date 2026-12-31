//! What the native format may have to change in an `edit-config` expression: a comment moves above
//! the assignment, and a control character in a string is escaped.

use super::quote;
use crate::native::{refused_character, starts_with_refused};

/// `expression` with an escape for each character in its strings that a manifest cannot hold, and
/// without its comments that `is_taken` accepts, or the space around it and at the end of a comment.
/// Then those comments as a manifest writes them.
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
            // Only what ends a line is not part of the comment, and a lone `\r` ends none.
            let comment = match rest.split_once('\n') {
                Some((line, _)) => line.strip_suffix('\r').unwrap_or(line),
                None => rest,
            };
            rest = &rest[comment.len()..];
            if is_taken(comment) {
                kept.truncate(kept.trim_end_matches([' ', '\t']).len());
                // Without the comment between them, these would be the end of a line.
                if kept.ends_with('\r') && rest.starts_with('\n') {
                    kept.push(' ');
                }
                comments.push(as_line(comment));
            } else {
                kept.push_str(comment.trim_end());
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
    (trimmed(&kept).to_owned(), comments)
}

/// `expression` without the space around it: only what the expression language ignores, so that no
/// character is lost that makes the expression invalid.
fn trimmed(expression: &str) -> &str {
    let mut text = expression;
    while let Some(rest) = text
        .strip_prefix([' ', '\t', '\n'])
        .or_else(|| text.strip_prefix("\r\n"))
    {
        text = rest;
    }
    while let Some(rest) = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix([' ', '\t', '\n']))
    {
        text = rest;
    }
    text
}

/// Whether `comment` cannot be inside `${...}` in a native manifest: a `}` would end it there, and
/// no manifest holds a control character as it is.
pub(super) fn is_unwritable(comment: &str) -> bool {
    comment.contains('}') || refused_character(comment).is_some()
}

/// `comment`, which starts with `//`, as a manifest has it, with the escape that a string would have
/// for each character a manifest cannot hold.
fn as_line(comment: &str) -> String {
    let text = comment[2..].chars().map(|character| match character {
        character if character.is_ascii_control() && character != '\t' => {
            quote::escaped(character, false)
        }
        character => character.to_string(),
    });
    let text: String = text.collect();
    format!("#{}", text.trim_end())
}

#[cfg(test)]
mod tests {
    use simple_expressions::types::expression::Expression;

    use super::*;

    /// Every expression of a few of these parts, which are those that a rewrite looks at and those
    /// that can become something else beside another.
    #[test]
    fn an_expression_is_as_valid_as_it_was_before_it_is_rewritten() {
        const PARTS: [&str; 12] = [
            "1", "+", "/", " ", "\r", "\n", "'", "\\", "// a", "// }", "\u{b}", "\u{a0}",
        ];
        let is_valid = |expression: &str| Expression::parse(expression).is_ok();
        let mut valid = 0;
        for length in 1..=5 {
            for number in 0..PARTS.len().pow(length) {
                let parts = (0..length).map(|at| PARTS[number / PARTS.len().pow(at) % PARTS.len()]);
                let expression: String = parts.collect();
                let expected = is_valid(&expression);
                valid += usize::from(expected);
                for is_taken in [is_unwritable, |_: &str| true] {
                    let (written, _) = rewritten(&expression, is_taken);
                    assert_eq!(
                        is_valid(&written),
                        expected,
                        "{expression:?} as {written:?}"
                    );
                }
            }
        }
        assert!(valid > 1000, "only {valid} are valid");
    }
}
