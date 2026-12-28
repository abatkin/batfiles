//! Recognize text that a message should not show because it may hold a credential.

/// Names whose value is a secret, wherever they appear in a longer name, in lower case.
const SECRET_NAMES: [&str; 9] = [
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api-key",
    "private-key",
    "authorization",
];

/// Whether `text`, a value or a piece of a manifest, may hold a credential: user information in
/// a URL, anything assigned to a name such as `password` or `API_TOKEN`, or a bearer token. This
/// errs towards yes, so an email address counts, but `git@host` and `@remote` do not.
pub(crate) fn may_hold_credentials(text: &str) -> bool {
    let text = unescaped(text);
    has_user_info(&text) || assigns_secret(&text)
}

/// `text` with each escaped `@` written out and each line that ends in `\` joined to the next,
/// as a TOML string reads them.
fn unescaped(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    let mut continued = false;
    for line in text.split_inclusive('\n') {
        let line = if continued { line.trim_start() } else { line };
        let kept = line.trim_end().strip_suffix('\\');
        continued = kept.is_some() || (continued && line.is_empty());
        joined.push_str(kept.unwrap_or(line));
    }
    ["\\u0040", "\\U00000040", "\\x40"]
        .iter()
        .fold(joined, |text, escape| text.replace(escape, "@"))
}

fn has_user_info(text: &str) -> bool {
    text.match_indices('@').any(|(at, _)| {
        let before = &text[..at];
        let starts_a_word = |before: &str| {
            before
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || "\"'`[({,=".contains(c))
        };
        let git_user = before
            .strip_suffix("git")
            .is_some_and(|before| starts_a_word(before) || before.ends_with("://"));
        !starts_a_word(before) && !git_user
    })
}

fn assigns_secret(text: &str) -> bool {
    let text = text.to_ascii_lowercase().replace('_', "-");
    let assigned = |name: &str| {
        text.match_indices(name).any(|(at, _)| {
            text[at + name.len()..]
                // The rest of the name, and of a dotted key.
                .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || "-.\"'".contains(c))
                .trim_start()
                .starts_with(['=', ':'])
        })
    };
    SECRET_NAMES.into_iter().any(assigned) || text.contains("bearer ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_information_and_assigned_secrets_count() {
        for text in [
            "https://user:hunter2@example.com",
            "https://hunter2@example.com",
            "origin = \"https://user:hunter2@example.com\", api = 1",
            "user:hunter2@example.com",
            "https://user:pa/git@example.com",
            r"https://user:hunter2\u0040example.com",
            r"https://user:hunter2\U00000040example.com",
            r"https://user:hunter2\x40example.com",
            "\"\"\"https://user:hunter2\\\n    @example.com\"\"\"",
            "\"\"\"https://user:hunter2\\  \r\n\r\n    @example.com\"\"\"",
            "db = { password = \"hunter2\" }",
            "\"api_key\" = 'hunter2'",
            "tokens.\"github\" = \"hunter2\"",
            "GITHUB_TOKEN=hunter2 gh release list",
            "AWS_SECRET_ACCESS_KEY = \"hunter2\"",
            "curl -H 'Authorization: Basic aHVudGVyMg'",
            "Bearer hunter2",
        ] {
            assert!(may_hold_credentials(text), "{text}");
        }
    }

    #[test]
    fn ordinary_manifest_text_does_not() {
        for text in [
            "source = \"@core/files/zshrc\"",
            "after = [\"corp\", \"@mise\"]",
            "url = \"git@github.com:me/dotfiles.git\"",
            "url = \"ssh://git@github.com/me/dotfiles.git\"",
            "url = \"https://github.com/me/dotfiles.git\"",
            "access = { kind = \"token\", since = 3 }",
            "command = \"gh auth token\"",
            "credentials = \"git\"",
            "dest = \"~/${env.TOKEN}\"",
        ] {
            assert!(!may_hold_credentials(text), "{text}");
        }
    }
}
