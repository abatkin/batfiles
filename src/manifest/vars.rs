//! Static strings and dynamic-variable declarations in `[vars]`. See [variable
//! syntax](../../docs/variables.md#variables).

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use super::DeclarationName;
use super::check::ManifestErrorKind;
use super::condition::Condition;
use super::diagnostic::ManifestError;
use super::duration::FriendlyDuration;
use super::template::TemplateString;
use super::trigger::RunCommand;
use crate::vars::name::VarName;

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

/// A `[vars]` entry as its schema reads it. [`into_spec`](Self::into_spec) decides its kind.
pub(super) enum VarFields {
    Static(TemplateString),
    Table(DeclarationFields),
}

impl VarFields {
    /// The declaration of the variable `name`, refusing a table that is neither a dynamic
    /// declaration nor a list of cases, or that mixes the two.
    pub fn into_spec(self, name: &VarName) -> Result<VarSpec, ManifestError> {
        match self {
            Self::Static(value) => Ok(VarSpec::Static(value)),
            Self::Table(fields) => fields.into_var(name),
        }
    }
}

impl<'de> Deserialize<'de> for VarFields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VarFieldsVisitor;

        impl<'de> Visitor<'de> for VarFieldsVisitor {
            type Value = VarFields;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string value, a dynamic-variable table, or a table of `cases`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<VarFields, E> {
                Ok(VarFields::Static(TemplateString::from(value.to_owned())))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<VarFields, A::Error> {
                DeclarationFields::deserialize(MapAccessDeserializer::new(map))
                    .map(VarFields::Table)
            }
        }

        deserializer.deserialize_any(VarFieldsVisitor)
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
    /// Never zero: rejected as the manifest is read.
    pub command_timeout: Option<FriendlyDuration>,
    pub cache: Option<FriendlyDuration>,
}

/// Every field a `[vars]` table may hold, before its kind is decided. The fields are listed
/// here rather than flattened from [`DynamicFields`], so that an invalid one is reported at its
/// own line.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct DeclarationFields {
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
    /// Decide whether the table of the variable `name` lists cases or is a dynamic declaration.
    fn into_var(self, name: &VarName) -> Result<VarSpec, ManifestError> {
        let record = DeclarationName::Var(name.clone());
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            cache: self.cache,
        };
        let Some(cases) = self.cases else {
            return dynamic
                .into_spec(record, |record| ManifestErrorKind::VariableUnsourced {
                    record,
                })
                .map(VarSpec::Dynamic);
        };
        let path = record.path();
        if let Some(field) = dynamic.first_present() {
            return Err(ManifestErrorKind::FieldBesideCases { record, field }
                .between_fields(["cases", field].map(|field| path.clone().key(field))));
        }
        if cases.is_empty() {
            return Err(ManifestErrorKind::CasesEmpty { record }.at(path.key("cases")));
        }
        let last = cases.len();
        cases
            .into_iter()
            .enumerate()
            .map(|(index, fields)| {
                let case = index + 1;
                if fields.when.is_none() && case < last {
                    let record = record.clone();
                    return Err(ManifestErrorKind::CaseHidesLater { record, case }
                        .at(path.clone().key("cases").index(index)));
                }
                fields.into_spec(DeclarationName::VarCase {
                    name: Box::new(name.clone()),
                    case,
                })
            })
            .collect::<Result<_, _>>()
            .map(VarSpec::Cases)
    }
}

impl CaseFields {
    /// Decide what the case `record` makes its variable: exactly one of `value` or `command`,
    /// with only that kind's fields.
    fn into_spec(self, record: DeclarationName) -> Result<CaseSpec, ManifestError> {
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            cache: self.cache,
        };
        let payload = match self.value {
            Some(value) => {
                if let Some(field) = dynamic.first_present() {
                    let path = record.path();
                    return Err(ManifestErrorKind::FieldBesideValue { record, field }
                        .between_fields(["value", field].map(|field| path.clone().key(field))));
                }
                CasePayload::Value(value)
            }
            None => CasePayload::Dynamic(
                dynamic.into_spec(record, |record| ManifestErrorKind::CaseUnsourced { record })?,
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
            ("cache", self.cache.is_some()),
        ]
        .into_iter()
        .find_map(|(field, present)| present.then_some(field))
    }

    /// The declaration of `record`, refusing one with no `command` as `unsourced` and a zero
    /// `command-timeout`.
    fn into_spec(
        self,
        record: DeclarationName,
        unsourced: impl FnOnce(DeclarationName) -> ManifestErrorKind,
    ) -> Result<DynamicVarSpec, ManifestError> {
        let path = record.path();
        let Some(command) = self.command else {
            return Err(unsourced(record).at(path));
        };
        if self
            .command_timeout
            .is_some_and(|value| value.get().is_zero())
        {
            return Err(
                ManifestErrorKind::CaptureTimeoutZero { record }.at(path.key("command-timeout"))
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
    use crate::manifest::file::ManifestFormat;
    use crate::manifest::{Manifest, ReadAs};
    use std::collections::BTreeMap;

    type Vars = BTreeMap<VarName, VarSpec>;

    /// The variables of a manifest whose `[vars]` holds `document`, or its whole error message.
    fn parse(document: &str) -> Result<Vars, String> {
        let document: toml::Table = toml::from_str(document).expect("valid TOML");
        let manifest = toml::Table::from_iter([("vars".to_owned(), document.into())]);
        Manifest::parse(&manifest.to_string(), ManifestFormat::Toml, ReadAs::Leaf)
            .map(|manifest| manifest.vars)
            .map_err(|error| error.to_string())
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
}
