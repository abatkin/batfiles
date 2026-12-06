//! Static strings and dynamic-variable declarations in `[vars]`. See [variable
//! syntax](../../docs/repoformat.md#variables).

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use super::condition::Condition;
use super::duration::FriendlyDuration;
use super::template::TemplateString;
use super::trigger::RunCommand;

/// A static string, dynamic-variable declaration, or list of cases from `[vars]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarSpec {
    /// A value written in the manifest: a template, evaluated when the variable is first read.
    Static(TemplateString),
    /// A value captured by running a command or looking up a release.
    Dynamic(DynamicVarSpec),
    /// The value of the first case whose guard holds. Never empty, and only the last case may
    /// lack a guard.
    Cases(Vec<CaseSpec>),
}

/// One case of a [`VarSpec::Cases`]: an optional guard and what the variable is when it is
/// chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseSpec {
    /// The guard; a case without one always matches.
    pub when: Option<Condition>,
    pub payload: CasePayload,
}

/// What a chosen case makes its variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CasePayload {
    /// A template, as a static `[vars]` value is.
    Value(TemplateString),
    /// A command or release lookup, as a dynamic declaration is.
    Dynamic(DynamicVarSpec),
}

impl<'de> Deserialize<'de> for VarSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VarSpecVisitor;

        impl<'de> Visitor<'de> for VarSpecVisitor {
            type Value = VarSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string value, a dynamic-variable table, or a table of `cases`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<VarSpec, E> {
                Ok(VarSpec::Static(TemplateString::from(value.to_owned())))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<VarSpec, A::Error> {
                DeclarationFields::deserialize(MapAccessDeserializer::new(map))?
                    .into_var()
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

/// Every field a `[vars]` table may hold, before its kind is decided. The fields are listed
/// here rather than flattened from [`DynamicFields`], so that an invalid one is reported at its
/// own line.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct DeclarationFields {
    cases: Option<Vec<CaseFields>>,
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
    github_release: Option<TemplateString>,
    github_url: Option<TemplateString>,
    timeout: Option<FriendlyDuration>,
    cache: Option<FriendlyDuration>,
}

/// Every field one case may hold, before its kind is decided, listed as
/// [`DeclarationFields`] lists them.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct CaseFields {
    when: Option<Condition>,
    value: Option<TemplateString>,
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
    github_release: Option<TemplateString>,
    github_url: Option<TemplateString>,
    timeout: Option<FriendlyDuration>,
    cache: Option<FriendlyDuration>,
}

/// Every field a dynamic declaration may hold, before its kind is decided.
struct DynamicFields {
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
    github_release: Option<TemplateString>,
    github_url: Option<TemplateString>,
    timeout: Option<FriendlyDuration>,
    cache: Option<FriendlyDuration>,
}

impl DeclarationFields {
    /// Decide whether the table lists cases or is a dynamic declaration, and refuse it if it
    /// is neither or mixes the two.
    fn into_var(self) -> Result<VarSpec, String> {
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            github_release: self.github_release,
            github_url: self.github_url,
            timeout: self.timeout,
            cache: self.cache,
        };
        let Some(cases) = self.cases else {
            return dynamic
                .into_spec(
                    "a dynamic-variable table needs `command` or `github-release`, or lists `cases`",
                )
                .map(VarSpec::Dynamic);
        };
        if let Some(field) = dynamic.first_present() {
            return Err(format!(
                "`{field}` cannot be written beside `cases`: a variable either lists `cases`, \
                 each with its own fields, or is one declaration"
            ));
        }
        if cases.is_empty() {
            return Err("`cases` is empty; list at least one case".to_owned());
        }
        let last = cases.len();
        cases
            .into_iter()
            .enumerate()
            .map(|(index, case)| {
                let number = index + 1;
                if case.when.is_none() && number < last {
                    return Err(format!(
                        "case {number} has no `when` but is not the last case; a case without \
                         `when` always matches, so no case after it could be chosen"
                    ));
                }
                case.into_spec()
                    .map_err(|error| format!("case {number}: {error}"))
            })
            .collect::<Result<_, _>>()
            .map(VarSpec::Cases)
    }
}

impl CaseFields {
    /// Decide what the case makes its variable: exactly one of `value`, `command`, or
    /// `github-release`, with only that kind's fields.
    fn into_spec(self) -> Result<CaseSpec, String> {
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            github_release: self.github_release,
            github_url: self.github_url,
            timeout: self.timeout,
            cache: self.cache,
        };
        let payload = match self.value {
            Some(value) => {
                if let Some(field) = dynamic.first_present() {
                    return Err(format!(
                        "`{field}` cannot be written beside `value`: a case chooses a string \
                         `value`, runs a `command`, or looks up a `github-release`, and each \
                         takes only its own fields"
                    ));
                }
                CasePayload::Value(value)
            }
            None => CasePayload::Dynamic(
                dynamic.into_spec("a case needs `value`, `command`, or `github-release`")?,
            ),
        };
        Ok(CaseSpec {
            when: self.when,
            payload,
        })
    }
}

impl DynamicFields {
    /// The first field written, in declaration order.
    fn first_present(&self) -> Option<&'static str> {
        [
            ("command", self.command.is_some()),
            ("capture", self.capture.is_some()),
            ("command-timeout", self.command_timeout.is_some()),
            ("github-release", self.github_release.is_some()),
            ("github-url", self.github_url.is_some()),
            ("timeout", self.timeout.is_some()),
            ("cache", self.cache.is_some()),
        ]
        .into_iter()
        .find_map(|(field, present)| present.then_some(field))
    }

    /// Decide the declaration's kind, refusing fields of both kinds, and refusing no source
    /// with `unsourced`.
    fn into_spec(self, unsourced: &str) -> Result<DynamicVarSpec, String> {
        let source = match (self.command, self.github_release) {
            (None, None) => return Err(unsourced.to_owned()),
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
                error.to_string().contains(
                    "expected a string value, a dynamic-variable table, or a table of `cases`"
                ),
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

    fn condition(source: &str) -> Option<Condition> {
        Some(Condition::new(source).expect("a valid condition"))
    }

    fn template(source: &str) -> TemplateString {
        TemplateString::from(source.to_owned())
    }

    #[test]
    fn cases_choose_a_value_a_command_or_a_release_each_with_its_own_fields() {
        let vars = parse(
            r#"
[email]
cases = [
  { when = "work && facts.os == 'macos'", command = ["corp-profile", "email"], cache = "1h" },
  { when = "work", github-release = "o/r", timeout = "2s" },
  { value = "me@${domain}" },
]
"#,
        )
        .expect("cases should parse");
        assert_eq!(
            var(&vars, "email"),
            &VarSpec::Cases(vec![
                CaseSpec {
                    when: condition("work && facts.os == 'macos'"),
                    payload: CasePayload::Dynamic(DynamicVarSpec {
                        source: DynamicSource::Command(CommandSource {
                            command: RunCommand::Args(vec![
                                template("corp-profile"),
                                template("email")
                            ]),
                            capture: CaptureMode::Stdout,
                            command_timeout: None,
                        }),
                        cache: Some(duration("1h")),
                    }),
                },
                CaseSpec {
                    when: condition("work"),
                    payload: CasePayload::Dynamic(DynamicVarSpec {
                        source: DynamicSource::GithubRelease(GithubReleaseSource {
                            repository: template("o/r"),
                            github_url: None,
                            timeout: Some(duration("2s")),
                        }),
                        cache: None,
                    }),
                },
                CaseSpec {
                    when: None,
                    payload: CasePayload::Value(template("me@${domain}")),
                },
            ])
        );
    }

    #[test]
    fn every_case_may_have_a_guard_and_none_need_be_unconditional() {
        let vars =
            parse("v = { cases = [{ when = 'a', value = 'x' }, { when = 'b', value = 'y' }] }")
                .expect("no unconditional case is needed");
        let VarSpec::Cases(cases) = var(&vars, "v") else {
            panic!("not cases");
        };
        assert!(cases.iter().all(|case| case.when.is_some()));
    }

    #[test]
    fn malformed_cases_are_refused_naming_the_case_and_the_rule() {
        for (cases, expected) in [
            ("[]", "`cases` is empty"),
            (
                "[{ value = 'a' }, { when = 'b', value = 'c' }]",
                "case 1 has no `when` but is not the last case",
            ),
            (
                "[{ when = 'a' }]",
                "case 1: a case needs `value`, `command`, or `github-release`",
            ),
            (
                "[{ when = 'a', value = 'x' }, { value = 'b', command = 'true' }]",
                "case 2: `command` cannot be written beside `value`",
            ),
            (
                "[{ value = 'b', cache = '1h' }]",
                "case 1: `cache` cannot be written beside `value`",
            ),
            (
                "[{ command = 'true', github-release = 'a/b' }]",
                "case 1: `command` cannot be written beside `github-release`",
            ),
            (
                "[{ command = 'true', command-timeout = '0s' }]",
                "case 1: `command-timeout` must be greater than zero",
            ),
            ("[{ unless = 'a', value = 'x' }]", "unknown field `unless`"),
            ("[{ value = 'x', cases = [] }]", "unknown field `cases`"),
        ] {
            let error = parse(&format!("v = {{ cases = {cases} }}\n")).expect_err(cases);
            assert!(error.to_string().contains(expected), "{cases}: {error}");
        }
    }

    #[test]
    fn cases_are_the_only_field_of_their_table() {
        for field in ["command = 'true'", "cache = '1h'", "github-release = 'a/b'"] {
            let error = parse(&format!("v = {{ cases = [{{ value = 'x' }}], {field} }}\n"))
                .expect_err(field);
            assert!(
                error
                    .to_string()
                    .contains("cannot be written beside `cases`"),
                "{field}: {error}"
            );
        }
    }

    #[test]
    fn an_invalid_field_is_reported_at_its_own_line() {
        for document in [
            "[email]\ncommand = 'true'\ncapture = 'stdout'\ncache = 'XX'\n",
            "[email]\ncases = [\n  { value = 'a', when = 'x' },\n  { command = 'true', cache = 'XX' },\n]\n",
        ] {
            let error = parse(document).expect_err("an invalid duration");
            let message = error.to_string();
            assert!(message.contains("line 4"), "{message}");
            assert!(
                message.contains("`XX` is not a valid duration"),
                "{message}"
            );
        }
    }

    #[test]
    fn a_rejected_field_names_its_line() {
        let error = parse("email = { command = [] }\n").expect_err("nothing to run");
        assert!(error.to_string().contains("line 1"), "{error}");
    }
}
