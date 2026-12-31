//! Strings in quotes, `${...}` in text, and where in the manifest each character came from.

use std::ops::Range;
use std::sync::Arc;

use simple_expressions::parser::{ParseOptions, parse_interpolation_at};
use simple_expressions::types::error::{Error as ExpressionError, ErrorKind};

use crate::syntax::SyntaxError;

/// What starts an interpolation, and with another `$` before it is only text.
pub(crate) const OPENER: &str = "${";

/// A TOML string: `"..."`, `'...'`, or either with its quotes tripled.
pub(super) struct Quoted {
    /// What the string holds.
    pub text: String,
    /// Whether it is in single quotes, which leave every character as it is written.
    pub is_literal: bool,
    /// The bytes it takes, quotes included.
    pub span: Range<usize>,
    /// Offsets in `text` and in the manifest where the two start to run in step.
    places: Vec<(usize, usize)>,
}

impl Quoted {
    /// Read the string whose opening quote is at byte `start` of `source`.
    pub fn read(source: &str, start: usize) -> Result<Self, SyntaxError> {
        let rest = &source[start..];
        let quote = if rest.starts_with('\'') { "'" } else { "\"" };
        let is_multiline = rest.starts_with(&quote.repeat(3));
        let delimiter = quote.repeat(if is_multiline { 3 } else { 1 });
        let mut string = Self {
            text: String::new(),
            is_literal: quote == "'",
            span: start..start,
            places: Vec::new(),
        };
        let mut at = start + delimiter.len();
        if is_multiline {
            at += newline_at(&source[at..]);
        }
        string.places.push((0, at));
        loop {
            let rest = &source[at..];
            let Some(next) = rest.chars().next() else {
                return Err(unclosed(start, &delimiter));
            };
            if rest.starts_with(&delimiter) {
                // Up to two quotes may come right before the three that close a string.
                let extra = match is_multiline {
                    true => rest[3..].chars().take(2).take_while(|c| *c == next).count(),
                    false => 0,
                };
                string.text.push_str(&rest[..extra]);
                string.span.end = at + extra + delimiter.len();
                return Ok(string);
            }
            if next == '\n' && !is_multiline {
                return Err(unclosed(start, &delimiter));
            }
            if next == '\\' && !string.is_literal {
                at = string.escape(source, at, is_multiline)?;
                string.places.push((string.text.len(), at));
            } else {
                string.text.push(next);
                at += next.len_utf8();
            }
        }
    }

    /// Add what the escape at `at` stands for, and return where it ends.
    fn escape(
        &mut self,
        source: &str,
        at: usize,
        is_multiline: bool,
    ) -> Result<usize, SyntaxError> {
        let rest = &source[at + 1..];
        let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if is_multiline && newline_at(&rest[blank..]) > 0 {
            let following = rest.trim_start_matches([' ', '\t', '\r', '\n']);
            return Ok(source.len() - following.len());
        }
        let name = rest.chars().next();
        let digits = match name {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        let character = match name {
            Some('b') => Some('\u{8}'),
            Some('t') => Some('\t'),
            Some('n') => Some('\n'),
            Some('f') => Some('\u{c}'),
            Some('r') => Some('\r'),
            Some('e') => Some('\u{1b}'),
            Some(same @ ('"' | '\\')) => Some(same),
            _ if digits > 0 => rest
                .get(1..=digits)
                .filter(|code| code.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|code| u32::from_str_radix(code, 16).ok())
                .and_then(char::from_u32),
            _ => None,
        };
        let Some(character) = character else {
            let end = at + 1 + name.map_or(0, char::len_utf8);
            return Err(SyntaxError::new(
                at..end,
                "not an escape a double-quoted string has: write `\\\\` for a backslash, or put \
                 the text in single quotes, which have no escapes",
            ));
        };
        self.text.push(character);
        Ok(at + 2 + digits)
    }

    /// Where the bytes `span` of `text` are in the manifest.
    pub fn place(&self, span: Range<usize>) -> Range<usize> {
        let place = |offset| {
            let step = self
                .places
                .partition_point(|(decoded, _)| *decoded <= offset);
            let (decoded, source) = self.places[step.saturating_sub(1)];
            source + (offset - decoded)
        };
        let start = place(span.start);
        // The character after an escape's is past the whole of the escape.
        start..place(span.end).max(start)
    }

    /// Whether batfiles would evaluate anything in the text, which has to be an expression if so.
    pub fn interpolates(&self) -> Result<bool, SyntaxError> {
        if self.is_literal {
            return Ok(false);
        }
        let text: Arc<str> = Arc::from(self.text.as_str());
        let mut interpolates = false;
        let mut from = 0;
        while let Some((at, is_escaped)) = next_opener(&text, from) {
            from = at + OPENER.len();
            if !is_escaped {
                interpolates = true;
                from = interpolation_end(&text, at).map_err(|error| SyntaxError {
                    span: self.place(error.span),
                    ..error
                })?;
            }
        }
        Ok(interpolates)
    }

    /// The text for a value that is never evaluated, with each `$${` made `${`. Single quotes
    /// leave the text alone, and in double quotes an unescaped `${` is an error.
    pub fn plain(self) -> Result<String, SyntaxError> {
        if self.is_literal {
            return Ok(self.text);
        }
        unescaped(&self.text)
            .map_err(|opener| not_a_template(self.place(opener..opener + OPENER.len())))
    }
}

/// How many bytes the newline that `text` starts with takes, or 0.
fn newline_at(text: &str) -> usize {
    ["\n", "\r\n"]
        .iter()
        .find(|newline| text.starts_with(**newline))
        .map_or(0, |newline| newline.len())
}

fn unclosed(start: usize, delimiter: &str) -> SyntaxError {
    SyntaxError::new(
        start..start + delimiter.len(),
        match delimiter.len() {
            1 => format!(
                "this quote is never closed: end the text with `{delimiter}` on the same line, \
                 or start it with `{}` to go on to the next",
                delimiter.repeat(3)
            ),
            _ => format!("this string is never closed: end it with `{delimiter}`"),
        },
    )
}

/// The first `${` in `text` at `from` or after, and whether the `$` before it makes it text.
fn next_opener(text: &str, from: usize) -> Option<(usize, bool)> {
    let at = from + text[from..].find(OPENER)?;
    Some((at, text[from..at].ends_with('$')))
}

/// `text` with each `$${` made `${`, or where its first unescaped `${` is.
fn unescaped(text: &str) -> Result<String, usize> {
    let mut plain = String::new();
    let mut from = 0;
    while let Some((at, is_escaped)) = next_opener(text, from) {
        if !is_escaped {
            return Err(at);
        }
        plain.push_str(&text[from..at - 1]);
        plain.push_str(OPENER);
        from = at + OPENER.len();
    }
    plain.push_str(&text[from..]);
    Ok(plain)
}

/// The text that `template` stands for, if it has nothing to evaluate.
pub(crate) fn literal_of_template(template: &str) -> Option<String> {
    unescaped(template).ok()
}

/// `text` as a template that is exactly it, with nothing to evaluate.
pub(crate) fn as_template(text: &str) -> String {
    text.replace(OPENER, "$${")
}

/// Where the interpolation at `start` of `source` ends, if it holds an expression.
pub(super) fn interpolation_end(source: &Arc<str>, start: usize) -> Result<usize, SyntaxError> {
    match parse_interpolation_at(source, start, &ParseOptions::default()) {
        Ok((_, end)) => Ok(end),
        Err(error) => Err(malformed(&error, start)),
    }
}

/// `expression`, which an interpolation holds, as it is written on its own. A `//` comment ends at
/// a `}` in the one and only with its line in the other, so a line ends where such a comment did.
pub(super) fn without_braces(expression: &str) -> String {
    let mut written = String::new();
    let mut quote = None;
    let mut is_escaped = false;
    let mut is_comment = false;
    for character in expression.chars() {
        if is_comment && character == '}' {
            written.push('\n');
            is_comment = false;
        }
        written.push(character);
        match quote {
            _ if is_comment => is_comment = character != '\n',
            _ if is_escaped => is_escaped = false,
            Some(_) if character == '\\' => is_escaped = true,
            Some(open) if character == open => quote = None,
            None if ['"', '\''].contains(&character) => quote = Some(character),
            None => is_comment = written.ends_with("//"),
            _ => {}
        }
    }
    written
}

/// What ends an error in an interpolation: advice for who writes the native format.
pub(super) const HOW_TO_QUOTE: &str =
    "; for text that is not an expression, use single quotes or `$${`";

fn malformed(error: &ExpressionError, start: usize) -> SyntaxError {
    let span = error
        .location()
        .map_or(start..start + OPENER.len(), |location| location.span());
    let message = match error.kind() {
        ErrorKind::Parse(message) => message.clone(),
        kind => kind.to_string(),
    };
    SyntaxError::new(span, format!("{message}{HOW_TO_QUOTE}"))
}

/// An unescaped `${` at `span`, in a value that is never evaluated.
pub(super) fn not_a_template(span: Range<usize>) -> SyntaxError {
    SyntaxError::new(
        span,
        "nothing is evaluated here, so `${` needs quoting: put the text in single quotes, or \
         write `$${` for a literal `${`",
    )
}
