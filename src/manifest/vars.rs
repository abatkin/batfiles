//! Static strings and dynamic-variable declarations in `[vars]`. See [variable
//! syntax](../../docs/repoformat.md#variables).

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use super::duration::FriendlyDuration;
use super::template::TemplateString;
use super::trigger::RunCommand;

/// A static string or dynamic-variable declaration from `[vars]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarSpec {
    /// A value written in the manifest: a template, evaluated when the variable is first read.
    Static(TemplateString),
    /// A value captured by running a command or looking up a release.
    Dynamic(DynamicVarSpec),
}

impl<'de> Deserialize<'de> for VarSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VarSpecVisitor;

        impl<'de> Visitor<'de> for VarSpecVisitor {
            type Value = VarSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string value or a dynamic-variable table")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<VarSpec, E> {
                Ok(VarSpec::Static(TemplateString::from(value.to_owned())))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<VarSpec, A::Error> {
                let fields = DeclarationFields::deserialize(MapAccessDeserializer::new(map))?;
                fields
                    .into_spec()
                    .map(VarSpec::Dynamic)
                    .map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_any(VarSpecVisitor)
    }
}

/// A dynamic variable: what captures its value, and how long a captured value is reused.
///
/// `cache` stays optional; the resolver applies its documented default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DynamicVarSpec {
    pub source: DynamicSource,
    pub cache: Option<FriendlyDuration>,
}

/// What captures a dynamic variable's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DynamicSource {
    /// A command, run in the declaring repository.
    Command(CommandSource),
    /// The tag of a GitHub repository's latest release.
    GithubRelease(GithubReleaseSource),
}

/// A command declaration's fields. `command-timeout` stays optional; the runner applies its
/// documented default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandSource {
    /// A template, or a list of templates, resolved in the declaring scope.
    pub command: RunCommand,
    pub capture: CaptureMode,
    /// Never zero: rejected as the document is read.
    pub command_timeout: Option<FriendlyDuration>,
}

/// A `github-release` declaration's fields. `timeout` stays optional; the lookup applies its
/// documented default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GithubReleaseSource {
    /// The repository as `OWNER/REPO`: a template, checked by manifest validation when it is
    /// literal and by [`ValueRule::GithubRepository`](super::check::ValueRule) when it resolves.
    pub repository: TemplateString,
    /// The host to ask, if not github.com. Checked like `repository`.
    pub github_url: Option<TemplateString>,
    /// Never zero: rejected as the document is read.
    pub timeout: Option<FriendlyDuration>,
}

/// Every field a dynamic-variable table may hold, before its kind is decided.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct DeclarationFields {
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
    github_release: Option<TemplateString>,
    github_url: Option<TemplateString>,
    timeout: Option<FriendlyDuration>,
    cache: Option<FriendlyDuration>,
}

impl DeclarationFields {
    /// Decide the declaration's kind, refusing a table with no source or fields of both kinds.
    fn into_spec(self) -> Result<DynamicVarSpec, String> {
        let source = match (self.command, self.github_release) {
            (None, None) => {
                return Err(
                    "a dynamic-variable table needs `command` or `github-release`".to_owned(),
                );
            }
            (Some(command), None) => {
                refuse_beside(
                    "command",
                    [
                        ("github-url", self.github_url.is_some()),
                        ("timeout", self.timeout.is_some()),
                    ],
                )?;
                DynamicSource::Command(CommandSource {
                    command,
                    capture: self.capture.unwrap_or_default(),
                    command_timeout: positive("command-timeout", self.command_timeout)?,
                })
            }
            (command, Some(repository)) => {
                refuse_beside(
                    "github-release",
                    [
                        ("command", command.is_some()),
                        ("capture", self.capture.is_some()),
                        ("command-timeout", self.command_timeout.is_some()),
                    ],
                )?;
                DynamicSource::GithubRelease(GithubReleaseSource {
                    repository,
                    github_url: self.github_url,
                    timeout: positive("timeout", self.timeout)?,
                })
            }
        };
        Ok(DynamicVarSpec {
            source,
            cache: self.cache,
        })
    }
}

/// Refuse the first of `others` that is present beside the source field `source`.
fn refuse_beside<const N: usize>(source: &str, others: [(&str, bool); N]) -> Result<(), String> {
    match others.into_iter().find(|(_, present)| *present) {
        Some((other, _)) => Err(format!(
            "`{other}` cannot be written beside `{source}`: a dynamic variable either runs a \
             `command` or looks up a `github-release`, and each takes only its own fields"
        )),
        None => Ok(()),
    }
}

/// An optional timeout, refused at zero.
fn positive(
    field: &str,
    timeout: Option<FriendlyDuration>,
) -> Result<Option<FriendlyDuration>, String> {
    if timeout.is_some_and(|value| value.get().is_zero()) {
        return Err(format!(
            "`{field}` must be greater than zero: a zero timeout would stop every capture \
             before it could produce a value"
        ));
    }
    Ok(timeout)
}

/// What a dynamic variable's value is taken from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CaptureMode {
    /// The command's trimmed standard output.
    #[default]
    Stdout,
    /// `"true"` for exit status zero, `"false"` otherwise.
    Status,
}

/// A command with its templates resolved: a shell command line, or an argument vector run
/// without a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandSpec {
    Shell(String),
    /// Never empty: rejected as the document is read.
    Args(Vec<String>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::name::VarName;
    use std::collections::BTreeMap;

    type Vars = BTreeMap<VarName, VarSpec>;

    fn parse(document: &str) -> Result<Vars, toml::de::Error> {
        toml::from_str(document)
    }

    fn var<'a>(vars: &'a Vars, name: &str) -> &'a VarSpec {
        vars.get(name).expect("declared")
    }

    fn duration(text: &str) -> FriendlyDuration {
        FriendlyDuration::new(text).expect("valid duration")
    }

    #[test]
    fn a_string_is_a_static_value_and_a_table_is_a_declaration() {
        let vars = parse(
            r#"
work = "false"
email = { command = ["git", "config", "user.email"], cache = "24h" }

[has_op]
command = "command -v op >/dev/null"
capture = "status"
command-timeout = "5s"
"#,
        )
        .expect("both spellings should parse");

        assert_eq!(
            var(&vars, "work"),
            &VarSpec::Static(TemplateString::from("false".to_owned()))
        );
        assert_eq!(
            var(&vars, "email"),
            &VarSpec::Dynamic(DynamicVarSpec {
                source: DynamicSource::Command(CommandSource {
                    command: RunCommand::Args(
                        ["git", "config", "user.email"]
                            .map(|part| TemplateString::from(part.to_owned()))
                            .to_vec()
                    ),
                    capture: CaptureMode::Stdout,
                    command_timeout: None,
                }),
                cache: Some(duration("24h")),
            })
        );
        assert_eq!(
            var(&vars, "has_op"),
            &VarSpec::Dynamic(DynamicVarSpec {
                source: DynamicSource::Command(CommandSource {
                    command: RunCommand::Shell(TemplateString::from(
                        "command -v op >/dev/null".to_owned()
                    )),
                    capture: CaptureMode::Status,
                    command_timeout: Some(duration("5s")),
                }),
                cache: None,
            })
        );
    }

    #[test]
    fn a_non_string_scalar_is_not_a_value() {
        for document in ["rank = 3", "work = true", "ratio = 1.5", "list = ['a']"] {
            let error = parse(document).expect_err("should not parse");
            assert!(
                error
                    .to_string()
                    .contains("expected a string value or a dynamic-variable table"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_declaration_needs_a_source() {
        let error = parse("[email]\ncache = '1h'\n").expect_err("a source is required");
        assert!(
            error
                .to_string()
                .contains("needs `command` or `github-release`"),
            "{error}"
        );
    }

    #[test]
    fn a_release_declaration_names_a_repository_and_its_host() {
        let vars = parse(
            r#"
[fzf]
github-release = "junegunn/fzf"
github-url = "https://ghe.example/"
timeout = "2s"
cache = "1h"
"#,
        )
        .expect("a release declaration");
        let VarSpec::Dynamic(DynamicVarSpec {
            source: DynamicSource::GithubRelease(release),
            cache,
        }) = var(&vars, "fzf")
        else {
            panic!("not a release declaration");
        };
        assert_eq!(release.repository.source(), "junegunn/fzf");
        assert_eq!(
            release.github_url.as_ref().map(TemplateString::source),
            Some("https://ghe.example/")
        );
        assert_eq!(release.timeout, Some(duration("2s")));
        assert_eq!(*cache, Some(duration("1h")));
    }

    #[test]
    fn a_declaration_is_exactly_one_kind() {
        for (document, field) in [
            ("github-release = 'a/b'\ncommand = 'true'", "command"),
            ("github-release = 'a/b'\ncapture = 'status'", "capture"),
            (
                "github-release = 'a/b'\ncommand-timeout = '1s'",
                "command-timeout",
            ),
            (
                "command = 'true'\ngithub-url = 'https://e.example'",
                "github-url",
            ),
            ("command = 'true'\ntimeout = '1s'", "timeout"),
        ] {
            let error = parse(&format!("[v]\n{document}\n")).expect_err("mixed kinds");
            assert!(
                error
                    .to_string()
                    .contains(&format!("`{field}` cannot be written beside")),
                "{error}"
            );
        }
    }

    #[test]
    fn command_and_release_fields_are_templates() {
        let vars = parse(
            r#"
mail = { command = ["git", "-C", "${dotdir}", "config", "user.email"] }
vault = { command = "op vault get ${vault}", capture = "status" }
tag = { github-release = "${fork}/fzf", github-url = "https://ghe.${domain}" }
"#,
        )
        .expect("templated fields");
        let VarSpec::Dynamic(DynamicVarSpec {
            source: DynamicSource::Command(mail),
            ..
        }) = var(&vars, "mail")
        else {
            panic!("not a command declaration");
        };
        let variables: Vec<_> = mail
            .command
            .parts()
            .iter()
            .flat_map(TemplateString::variables)
            .collect();
        assert_eq!(variables, ["dotdir"]);
        let VarSpec::Dynamic(DynamicVarSpec {
            source: DynamicSource::GithubRelease(tag),
            ..
        }) = var(&vars, "tag")
        else {
            panic!("not a release declaration");
        };
        assert_eq!(tag.repository.source(), "${fork}/fzf");
        assert!(tag.repository.literal().is_none());
    }

    #[test]
    fn an_unknown_declaration_field_is_reported_by_name() {
        let error = parse("[email]\ncommand = 'true'\nchache = '1h'\n").expect_err("typo");
        assert!(
            error.to_string().contains("unknown field `chache`"),
            "{error}"
        );
    }

    #[test]
    fn capture_accepts_only_its_two_spellings() {
        let error =
            parse("[email]\ncommand = 'true'\ncapture = 'stderr'\n").expect_err("no stderr");
        assert!(
            error.to_string().contains("unknown variant `stderr`"),
            "{error}"
        );
    }

    #[test]
    fn a_command_is_a_string_or_a_list_of_strings() {
        let error = parse("[email]\ncommand = 3\n").expect_err("not a command");
        assert!(
            error
                .to_string()
                .contains("a shell command string or a list of arguments"),
            "{error}"
        );
    }

    #[test]
    fn an_empty_command_list_is_rejected_with_the_rule() {
        let error = parse("[email]\ncommand = []\n").expect_err("nothing to run");
        let message = error.to_string();
        assert!(message.contains("has nothing to run"), "{message}");
    }

    #[test]
    fn a_zero_command_timeout_is_rejected_and_a_zero_cache_is_not() {
        let error = parse("[email]\ncommand = 'true'\ncommand-timeout = '0s'\n")
            .expect_err("a zero timeout is not a coherent request");
        assert!(
            error
                .to_string()
                .contains("`command-timeout` must be greater than zero"),
            "{error}"
        );
        let error = parse("[tag]\ngithub-release = 'a/b'\ntimeout = '0s'\n")
            .expect_err("a zero timeout is not a coherent request");
        assert!(
            error
                .to_string()
                .contains("`timeout` must be greater than zero"),
            "{error}"
        );
        assert!(parse("[email]\ncommand = 'true'\ncommand-timeout = '1ms'\n").is_ok());
        assert!(parse("[email]\ncommand = 'true'\ncache = '0s'\n").is_ok());
    }

    #[test]
    fn a_rejected_field_names_its_line() {
        let error = parse("email = { command = [] }\n").expect_err("nothing to run");
        assert!(error.to_string().contains("line 1"), "{error}");
    }
}
