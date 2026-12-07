//! A forge repository's credential, from Git's configured helpers, asked as Git asks them for
//! a clone over HTTPS and without prompting.
#![cfg_attr(not(test), expect(dead_code))]

use std::fmt;

use super::process;

/// A password Git supplied, which a forge's API takes as a token. Never displayed.
pub(crate) struct Token(String);

impl Token {
    /// The secret itself, for the one header that carries it.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

/// Ask Git's helpers for the password of the repository `OWNER/REPO` under `origin`, an
/// `https://` URL with an optional path prefix. `None` when Git supplies no nonempty password,
/// or cannot be run.
pub(crate) fn fill(origin: &str, repository: &str) -> Option<Token> {
    ask(origin, repository, &[])
}

/// [`fill`], with `config` as Git `-c` settings after the user's own.
#[cfg(all(test, unix))]
pub(crate) fn fill_with(origin: &str, repository: &str, config: &[&str]) -> Option<Token> {
    ask(origin, repository, config)
}

fn ask(origin: &str, repository: &str, config: &[&str]) -> Option<Token> {
    let output = process::credential_fill(&query(origin, repository)?, config).ok()?;
    if !output.status.success() {
        return None;
    }
    password(&output.stdout)
}

/// The `git credential` input for `repository` under `origin`: its protocol, its host and port
/// as written, and the path `<prefix>/OWNER/REPO.git`, percent-decoded and without a leading
/// `/`, as Git describes a clone URL. `credential.useHttpPath` decides whether helpers see the
/// path. `None` if a field holds a carriage return, line feed, or NUL, which would end it early
/// and could name another credential.
fn query(origin: &str, repository: &str) -> Option<String> {
    let uri = origin.parse::<ureq::http::Uri>().ok()?;
    let protocol = uri.scheme_str()?.to_ascii_lowercase();
    let host = uri.authority()?.as_str();
    let prefix = percent_encoding::percent_decode_str(uri.path().trim_matches('/'))
        .decode_utf8()
        .ok()?;
    let path = if prefix.is_empty() {
        format!("{repository}.git")
    } else {
        format!("{prefix}/{repository}.git")
    };
    let fields = [protocol.as_str(), host, path.as_str()];
    if fields
        .iter()
        .any(|field| field.contains(['\r', '\n', '\0']))
    {
        return None;
    }
    Some(format!("protocol={protocol}\nhost={host}\npath={path}\n\n"))
}

/// The nonempty `password` in Git's answer. The username plays no part.
fn password(answer: &[u8]) -> Option<Token> {
    let answer = std::str::from_utf8(answer).ok()?;
    answer
        .lines()
        .find_map(|line| line.strip_prefix("password="))
        .filter(|password| !password.is_empty())
        .map(|password| Token(password.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_names_the_repository_as_a_clone_url_would() {
        assert_eq!(
            query("https://github.com", "jdx/hk").as_deref(),
            Some("protocol=https\nhost=github.com\npath=jdx/hk.git\n\n")
        );
        assert_eq!(
            query("HTTPS://ghe.example.com:8443/git%20hub/", "platform/deploy").as_deref(),
            Some("protocol=https\nhost=ghe.example.com:8443\npath=git hub/platform/deploy.git\n\n")
        );
    }

    #[test]
    fn a_field_that_would_break_a_line_skips_the_query() {
        for origin in [
            "https://ghe.example.com/a%0Ahost=other.example.com",
            "https://ghe.example.com/a%0Db",
            "https://ghe.example.com/a%00b",
        ] {
            assert_eq!(query(origin, "platform/deploy"), None, "{origin}");
        }
    }

    #[test]
    fn only_a_nonempty_password_is_a_token() {
        let token = |answer: &str| password(answer.as_bytes()).map(|token| token.0);
        assert_eq!(
            token("protocol=https\nhost=github.com\nusername=me\npassword=ghp_x\n").as_deref(),
            Some("ghp_x")
        );
        assert_eq!(token("username=me\npassword=\n"), None);
        assert_eq!(token("username=ghp_x\n"), None);
        assert_eq!(format!("{:?}", Token("ghp_x".to_owned())), "Token(..)");
    }

    /// What Git asked a helper that records its input in `log` and supplies `password`, with
    /// `use_http_path` as `credential.useHttpPath`, and the token Git then answered with.
    #[cfg(unix)]
    fn asked(password: &str, use_http_path: bool) -> (String, Option<String>) {
        use std::io::Read as _;

        let log = tempfile::NamedTempFile::new().expect("a log file");
        let helper = format!(
            "credential.helper=!f() {{ cat >'{}'; printf 'username=someone\\npassword={password}\\n'; }}; f",
            log.path().display()
        );
        let use_http_path = format!("credential.useHttpPath={use_http_path}");
        let token = fill_with(
            "https://ghe.example.com:8443/git",
            "platform/deploy",
            &["credential.helper=", &helper, &use_http_path],
        );
        let mut input = String::new();
        log.reopen()
            .expect("the log")
            .read_to_string(&mut input)
            .expect("the helper's input");
        (input, token.map(|token| token.0))
    }

    #[cfg(unix)]
    #[test]
    fn helpers_see_the_repository_path_only_under_use_http_path() {
        let (input, token) = asked("ghp_x", false);
        assert_eq!(token.as_deref(), Some("ghp_x"));
        assert!(input.contains("protocol=https\n"), "{input}");
        assert!(input.contains("host=ghe.example.com:8443\n"), "{input}");
        assert!(!input.contains("path="), "{input}");

        let (input, _) = asked("ghp_x", true);
        assert!(input.contains("path=git/platform/deploy.git\n"), "{input}");
    }

    #[cfg(unix)]
    #[test]
    fn a_decoded_line_break_asks_no_helper() {
        use std::io::Read as _;

        let log = tempfile::NamedTempFile::new().expect("a log file");
        let helper = format!(
            "credential.helper=!f() {{ cat >'{}'; echo password=ghp_x; }}; f",
            log.path().display()
        );
        let token = fill_with(
            "https://ghe.example.com/git%0Ahost=other.example.com",
            "platform/deploy",
            &["credential.helper=", &helper],
        );
        assert!(token.is_none());
        let mut input = String::new();
        log.reopen()
            .expect("the log")
            .read_to_string(&mut input)
            .expect("the log's contents");
        assert_eq!(input, "", "a helper was asked");
    }

    #[cfg(unix)]
    #[test]
    fn git_never_prompts_for_what_its_helpers_lack() {
        // With an empty password Git would ask for one; it must give up instead.
        let (input, token) = asked("", false);
        assert!(input.contains("host=ghe.example.com:8443"), "{input}");
        assert_eq!(token, None);
    }
}
