//! Static strings and dynamic-variable declarations in `[vars]`. See [variable
//! syntax](../../docs/variables.md#variables).

use serde::{Deserialize, Serialize};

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
    /// A template or command with no guard.
    Single(VarPayload),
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
    pub payload: VarPayload,
}

/// The source of a variable, declared directly or in a case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarPayload {
    /// A template evaluated when the variable is first read.
    Value(TemplateString),
    /// A command that captures the value.
    Dynamic(DynamicVarSpec),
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

/// Every field a `[vars]` record may hold. [`into_spec`](Self::into_spec) decides its kind. The
/// fields are listed here rather than flattened from [`DynamicFields`], so that an invalid one is
/// reported where it is written.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct VarFields {
    value: Option<TemplateString>,
    cases: Option<Vec<CaseFields>>,
    command: Option<RunCommand>,
    capture: Option<CaptureMode>,
    command_timeout: Option<FriendlyDuration>,
    cache: Option<FriendlyDuration>,
}

/// Every field one case may hold, before its kind is decided, listed as
/// [`VarFields`] lists them.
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

impl VarFields {
    /// The declaration of the variable `name`: a static value, a list of cases, or a dynamic
    /// declaration.
    pub fn into_spec(self, name: &VarName) -> Result<VarSpec, ManifestError> {
        let record = DeclarationName::Var(name.clone());
        let dynamic = DynamicFields {
            command: self.command,
            capture: self.capture,
            command_timeout: self.command_timeout,
            cache: self.cache,
        };
        let Some(cases) = self.cases else {
            return dynamic
                .into_payload(self.value, record)
                .map(VarSpec::Single);
        };
        let path = record.path();
        if self.value.is_some() {
            let other = "a block of cases";
            return Err(ManifestErrorKind::SecondSource { record, other }
                .between_fields(["value", "cases"].map(|field| path.clone().key(field))));
        }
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
        Ok(CaseSpec {
            when: self.when,
            payload: dynamic.into_payload(self.value, record)?,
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

    /// A value stands alone. Otherwise a command is required.
    fn into_payload(
        self,
        value: Option<TemplateString>,
        record: DeclarationName,
    ) -> Result<VarPayload, ManifestError> {
        if let Some(value) = value {
            if let Some(field) = self.first_present() {
                let path = record.path();
                let error = match field {
                    "command" => ManifestErrorKind::SecondSource {
                        record,
                        other: "a `command`",
                    },
                    _ => ManifestErrorKind::FieldBesideValue { record, field },
                };
                return Err(
                    error.between_fields(["value", field].map(|field| path.clone().key(field)))
                );
            }
            return Ok(VarPayload::Value(value));
        }
        let path = record.path();
        let Some(command) = self.command else {
            return Err(ManifestErrorKind::VariableUnsourced { record }.at(path));
        };
        if self
            .command_timeout
            .is_some_and(|value| value.get().is_zero())
        {
            return Err(
                ManifestErrorKind::CaptureTimeoutZero { record }.at(path.key("command-timeout"))
            );
        }
        Ok(VarPayload::Dynamic(DynamicVarSpec {
            command,
            capture: self.capture.unwrap_or_default(),
            command_timeout: self.command_timeout,
            cache: self.cache,
        }))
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
    use crate::manifest::{Manifest, ReadAs};
    use std::collections::BTreeMap;

    type Vars = BTreeMap<VarName, VarSpec>;

    /// The variables of a manifest whose `[vars]` holds `document`, or its whole error message.
    fn parse(document: &str) -> Result<Vars, String> {
        Manifest::parse(&format!("[vars]\n{document}\n"), ReadAs::Leaf)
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
    fn text_is_a_static_value_and_a_command_is_a_declaration() {
        let vars = parse(
            r#"
work: false
email: command=[git, config, user.email] cache=24h
has_op: command="command -v op >/dev/null"
  capture=status
  command-timeout=5s
"#,
        )
        .expect("both kinds should parse");

        assert_eq!(
            var(&vars, "work"),
            &VarSpec::Single(VarPayload::Value(template("false")))
        );
        assert_eq!(
            var(&vars, "email"),
            &VarSpec::Single(VarPayload::Dynamic(DynamicVarSpec {
                command: RunCommand::Args(
                    ["git", "config", "user.email"]
                        .map(|part| TemplateString::from(part.to_owned()))
                        .to_vec()
                ),
                capture: CaptureMode::Stdout,
                command_timeout: None,
                cache: Some(duration("24h")),
            }))
        );
        assert_eq!(
            var(&vars, "has_op"),
            &VarSpec::Single(VarPayload::Dynamic(DynamicVarSpec {
                command: RunCommand::Shell(TemplateString::from(
                    "command -v op >/dev/null".to_owned()
                )),
                capture: CaptureMode::Status,
                command_timeout: Some(duration("5s")),
                cache: None,
            }))
        );
    }

    #[test]
    fn a_list_is_not_a_value() {
        let error = parse("list: [a]").expect_err("should not parse");
        assert!(error.contains("a variable holds one string"), "{error}");
    }

    #[test]
    fn a_declaration_needs_a_source() {
        let error = parse("email: cache=1h").expect_err("a source is required");
        assert!(
            error.contains("needs a value, `command=`, or a block of cases"),
            "{error}"
        );
    }

    #[test]
    fn release_lookup_fields_are_unknown() {
        for (field, name) in [
            ("github-release=a/b", "github-release"),
            ("github-url=https://e.example", "github-url"),
            ("timeout=1s", "timeout"),
        ] {
            for document in [
                format!("v: command=true {field}"),
                format!("v: {{\n  command=true {field}\n}}"),
            ] {
                let error = parse(&document).expect_err(field);
                assert!(error.contains(&format!(" takes no `{name}`")), "{error}");
            }
        }
    }

    #[test]
    fn command_fields_are_templates() {
        let vars = parse(
            r#"
mail: command=[git, -C, "${dotdir}", config, user.email]
vault: command="op vault get ${vault}" capture=status
"#,
        )
        .expect("templated fields");
        let variables = |name: &str| -> Vec<String> {
            let VarSpec::Single(VarPayload::Dynamic(spec)) = var(&vars, name) else {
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
        let error = parse("email: command=true chache=1h").expect_err("typo");
        assert!(
            error.to_string().contains("a variable takes no `chache`"),
            "{error}"
        );
    }

    #[test]
    fn capture_accepts_only_its_two_spellings() {
        let error = parse("email: command=true capture=stderr").expect_err("no stderr");
        assert!(
            error.contains("`capture` must be `stdout` or `status`, not `stderr`"),
            "{error}"
        );
    }

    #[test]
    fn an_empty_command_list_is_rejected_with_the_rule() {
        let error = parse("email: command=[]").expect_err("nothing to run");
        let message = error.to_string();
        assert!(message.contains("has nothing to run"), "{message}");
    }

    #[test]
    fn a_zero_command_timeout_is_rejected_and_a_zero_cache_is_not() {
        let error = parse("email: command=true command-timeout=0s")
            .expect_err("a zero timeout is not a coherent request");
        assert!(
            error
                .to_string()
                .contains("`command-timeout` must be greater than zero"),
            "{error}"
        );
        assert!(parse("email: command=true command-timeout=1ms").is_ok());
        assert!(parse("email: command=true cache=0s").is_ok());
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
email: {
  command=[corp-profile, email] cache=1h when="work && facts.os == 'macos'"
  command=work-email capture=stdout command-timeout=2s when=work
  "me@${domain}"
}
"#,
        )
        .expect("cases should parse");
        assert_eq!(
            var(&vars, "email"),
            &VarSpec::Cases(vec![
                CaseSpec {
                    when: condition("work && facts.os == 'macos'"),
                    payload: VarPayload::Dynamic(DynamicVarSpec {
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
                    payload: VarPayload::Dynamic(DynamicVarSpec {
                        command: RunCommand::Shell(template("work-email")),
                        capture: CaptureMode::Stdout,
                        command_timeout: Some(duration("2s")),
                        cache: None,
                    }),
                },
                CaseSpec {
                    when: None,
                    payload: VarPayload::Value(template("me@${domain}")),
                },
            ])
        );
    }

    #[test]
    fn every_case_may_have_a_guard_and_none_need_be_unconditional() {
        let vars =
            parse("v: {\n  x when=a\n  y when=b\n}").expect("no unconditional case is needed");
        let VarSpec::Cases(cases) = var(&vars, "v") else {
            panic!("not cases");
        };
        assert!(cases.iter().all(|case| case.when.is_some()));
    }

    #[test]
    fn malformed_cases_are_refused_naming_the_case_and_the_rule() {
        for (cases, expected) in [
            ("", "the block is empty"),
            (
                "a\n  c when=b",
                "case 1 has no `when` but is not the last case",
            ),
            ("when=a", "neither a value nor a `command=`"),
            (
                "x when=a\n  b command=true",
                "case 2 cannot have both a value and a `command`",
            ),
            (
                "b cache=1h",
                "case 1 has a static value. `cache` is only valid with `command=`",
            ),
            (
                "command=true command-timeout=0s",
                "case 1: `command-timeout` must be greater than zero",
            ),
            ("x unless=a", "a case takes no `unless`"),
            ("x cases=[]", "a case takes no `cases`"),
        ] {
            let error = parse(&format!("v: {{\n  {cases}\n}}")).expect_err(cases);
            assert!(error.to_string().contains(expected), "{cases}: {error}");
        }
    }

    #[test]
    fn a_variable_with_cases_has_no_other_field() {
        for field in ["command=true", "cache=1h", "capture=status"] {
            let error = parse(&format!("v: {field} {{\n  x\n}}")).expect_err(field);
            assert!(
                error
                    .to_string()
                    .contains("cannot be written beside a block of cases"),
                "{field}: {error}"
            );
        }
    }
}
