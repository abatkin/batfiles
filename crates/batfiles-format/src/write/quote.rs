//! Strings and keys as both formats write them.

/// Whether `character` shows as nothing, as a space, or as a change of direction, so that a string
/// has to be read with its escape to be understood. TOML allows no control character but a tab.
fn is_invisible(character: char) -> bool {
    character.is_control()
        || character.is_whitespace() && character != ' '
        || matches!(
            character,
            '\u{ad}'
                | '\u{61c}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}'
                | '\u{feff}'
        )
}

/// Whether `text` can only be written with an escape on one line.
pub(super) fn needs_escape(text: &str) -> bool {
    text.contains(is_invisible)
}

/// Whether `text` is easier to read over several lines: whether it has more than one of its own.
fn is_multiline(text: &str) -> bool {
    text.trim_end_matches('\n').contains('\n')
}

/// `text` as a TOML string, with as few escapes as it can have.
pub(super) fn string(text: &str) -> String {
    let has_escapes = match is_multiline(text) {
        true => text.contains('\\') || text.contains("\"\"\""),
        false => text.contains(['\\', '"']),
    };
    single(text)
        .filter(|_| has_escapes)
        .unwrap_or_else(|| double(text))
}

/// `text` in single quotes, if they can hold it.
pub(super) fn single(text: &str) -> Option<String> {
    if !is_multiline(text) {
        let is_possible = !text.contains('\'') && !needs_escape(text);
        return is_possible.then(|| format!("'{text}'"));
    }
    let is_possible = !text.contains("'''")
        && !text.ends_with('\'')
        && !text.contains(|c| is_invisible(c) && c != '\n' && c != '\t');
    is_possible.then(|| format!("'''\n{text}'''"))
}

/// `text` in double quotes.
pub(super) fn double(text: &str) -> String {
    if !is_multiline(text) {
        let escaped: String = text.chars().map(|c| escaped(c, c == '"')).collect();
        return format!("\"{escaped}\"");
    }
    let mut written = "\"\"\"\n".to_owned();
    let mut quotes = 0;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        quotes = if character == '"' { quotes + 1 } else { 0 };
        // Three in a row would end the string, as would one more before the three that do.
        let ends = quotes == 3 || quotes > 0 && characters.peek().is_none();
        if ends {
            quotes = 0;
        }
        match character {
            '\n' | '\t' => written.push(character),
            _ => written.push_str(&escaped(character, ends)),
        }
    }
    written + "\"\"\""
}

/// `character` as a string in double quotes has it. A quote is escaped if it `ends` the string.
pub(super) fn escaped(character: char, ends: bool) -> String {
    match character {
        '"' if ends => "\\\"".to_owned(),
        '\\' => "\\\\".to_owned(),
        '\n' => "\\n".to_owned(),
        '\t' => "\\t".to_owned(),
        '\r' => "\\r".to_owned(),
        _ if !is_invisible(character) => character.to_string(),
        _ => match u32::from(character) {
            code @ 0x1_0000.. => format!("\\U{code:08X}"),
            code => format!("\\u{code:04X}"),
        },
    }
}

/// `parts` as one dotted key of either format, with quotes around each part that needs them. It is on
/// one line, with control characters escaped, so a message can show it.
pub fn dotted_key(parts: &[impl AsRef<str>]) -> String {
    let parts: Vec<String> = parts.iter().map(|part| key(part.as_ref())).collect();
    parts.join(".")
}

fn key(part: &str) -> String {
    let is_bare = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
    if !part.is_empty() && part.bytes().all(is_bare) {
        return part.to_owned();
    }
    let is_literal = part.contains(['\\', '"']) && !part.contains('\'') && !needs_escape(part);
    if is_literal {
        return format!("'{part}'");
    }
    let escaped: String = part.chars().map(|c| escaped(c, c == '"')).collect();
    format!("\"{escaped}\"")
}
