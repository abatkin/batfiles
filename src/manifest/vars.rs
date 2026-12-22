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
    /// A value captured by running a command.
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
    /// A command, as a dynamic declaration is.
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

/// A dynamic variable: the command that captures its value, and how long a captured value is
/// reused.
///
/// `command-timeout` and `cache` stay optional; the runner and the resolver apply their
/// documented defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DynamicVarSpec {
    /// A template, or a list of templates, resolved in the declaring scope.
    pub command: RunCommand,
    pub capture: CaptureMode,
    /// Never zero: rejected as the document is read.
    pub command_timeout: Option<FriendlyDuration>,
    pub cache: Option<FriendlyDuration>,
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
    cache: Option<FriendlyDuration>,
}

/// Every field a dynamic declaration may hold, before it is checked.
struct DynamicFields {
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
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
            cache: self.cache,
        };
        let Some(cases) = self.cases else {
            return dynamic
                .into_spec("a dynamic-variable table needs `command`, or lists `cases`")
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
    /// Decide what the case makes its variable: exactly one of `value` or `command`, with only
    /// that kind's fields.
    fn into_spec(self) -> Result<CaseSpec, String> {
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            cache: self.cache,
        };
        let payload = match self.value {
            Some(value) => {
                if let Some(field) = dynamic.first_present() {
                    return Err(format!(
                        "`{field}` cannot be written beside `value`: a case chooses a string \
                         `value` or runs a `command`, and each takes only its own fields"
                    ));
                }
                CasePayload::Value(value)
            }
            None => CasePayload::Dynamic(dynamic.into_spec("a case needs `value` or `command`")?),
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
            ("cache", self.cache.is_some()),
        ]
        .into_iter()
        .find_map(|(field, present)| present.then_some(field))
    }

    /// The declaration, refusing one with no `command` with `unsourced` and a zero
    /// `command-timeout`.
    fn into_spec(self, unsourced: &str) -> Result<DynamicVarSpec, String> {
        let command = self.command.ok_or_else(|| unsourced.to_owned())?;
        if self
            .command_timeout
            .is_some_and(|value| value.get().is_zero())
        {
            return Err(
                "`command-timeout` must be greater than zero: a zero timeout would stop \
                        every capture before it could produce a value"
                    .to_owned(),
            );
        }
        Ok(DynamicVarSpec {
            command,
            capture: self.capture.unwrap_or_default(),
            command_timeout: self.command_timeout,
            cache: self.cache,
        })
    }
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
                command: RunCommand::Args(
                    ["git", "config", "user.email"]
                        .map(|part| TemplateString::from(part.to_owned()))
                        .to_vec()
                ),
                capture: CaptureMode::Stdout,
                command_timeout: None,
                cache: Some(duration("24h")),
            })
        );
        assert_eq!(
            var(&vars, "has_op"),
            &VarSpec::Dynamic(DynamicVarSpec {
                command: RunCommand::Shell(TemplateString::from(
                    "command -v op >/dev/null".to_owned()
                )),
                capture: CaptureMode::Status,
                command_timeout: Some(duration("5s")),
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
                .contains("needs `command`, or lists `cases`"),
            "{error}"
        );
    }

    #[test]
    fn release_lookup_fields_are_unknown() {
        for field in ["github-release = 'a/b'", "github-url = 'https://e.example'"] {
            let error = parse(&format!("[v]\ncommand = 'true'\n{field}\n")).expect_err(field);
            assert!(
                error.to_string().contains("unknown field `github-"),
                "{error}"
            );
            let error = parse(&format!("v = {{ cases = [{{ {field} }}] }}\n")).expect_err(field);
            assert!(
                error.to_string().contains("unknown field `github-"),
                "{error}"
            );
        }
        let error = parse("[v]\ncommand = 'true'\ntimeout = '1s'\n").expect_err("no timeout");
        assert!(
            error.to_string().contains("unknown field `timeout`"),
            "{error}"
        );
    }

    #[test]
    fn command_fields_are_templates() {
        let vars = parse(
            r#"
mail = { command = ["git", "-C", "${dotdir}", "config", "user.email"] }
vault = { command = "op vault get ${vault}", capture = "status" }
"#,
        )
        .expect("templated fields");
        let variables = |name: &str| -> Vec<String> {
            let VarSpec::Dynamic(spec) = var(&vars, name) else {
                panic!("not a command declaration");
            };
            spec.command
                .parts()
                .iter()
                .flat_map(TemplateString::variables)
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(variables("mail"), ["dotdir"]);
        assert_eq!(variables("vault"), ["vault"]);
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
    fn cases_choose_a_value_or_a_command_each_with_its_own_fields() {
        let vars = parse(
            r#"
[email]
cases = [
  { when = "work && facts.os == 'macos'", command = ["corp-profile", "email"], cache = "1h" },
  { when = "work", command = "work-email", capture = "stdout", command-timeout = "2s" },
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
                        command: RunCommand::Args(vec![
                            template("corp-profile"),
                            template("email")
                        ]),
                        capture: CaptureMode::Stdout,
                        command_timeout: None,
                        cache: Some(duration("1h")),
                    }),
                },
                CaseSpec {
                    when: condition("work"),
                    payload: CasePayload::Dynamic(DynamicVarSpec {
                        command: RunCommand::Shell(template("work-email")),
                        capture: CaptureMode::Stdout,
                        command_timeout: Some(duration("2s")),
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
                "case 1: a case needs `value` or `command`",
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
        for field in ["command = 'true'", "cache = '1h'", "capture = 'status'"] {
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
