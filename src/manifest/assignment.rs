//! What an [`edit-config`](../../docs/actions/edit-config.md) action declares: the format of the
//! file it edits, and the values it assigns there.

use std::fmt;
use std::path::Path;

use batfiles_format::dotted_key;
use serde::Deserialize;

use crate::manifest::data::DataValue;
use crate::manifest::template::TemplateString;
use crate::manifest::template::typed::TypedExpression;

/// A structured file format whose values can be assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ConfigFormat {
    Json,
    /// JSON with `//` and `/* */` comments and trailing commas.
    Jsonc,
    Toml,
    Yaml,
}

impl ConfigFormat {
    /// The format `path`'s extension names, in any case.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "json" => Some(Self::Json),
            "jsonc" => Some(Self::Jsonc),
            "toml" => Some(Self::Toml),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }
}

/// The format's name, as a message writes it.
impl fmt::Display for ConfigFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Json => "JSON",
            Self::Jsonc => "JSONC",
            Self::Toml => "TOML",
            Self::Yaml => "YAML",
        })
    }
}

/// One assignment of an `edit-config` block.
#[derive(Debug, Deserialize)]
#[serde(try_from = "AssignmentFields")]
pub(crate) struct Assignment {
    pub path: ConfigPath,
    pub source: AssignmentSource,
}

/// Where an assignment's value comes from.
#[derive(Debug)]
pub(crate) enum AssignmentSource {
    /// The value itself. `${...}` in a string is not a template.
    Value(DataValue),
    /// An expression for the value, evaluated only when the value is needed.
    Expression(TypedExpression),
    /// A template for the value, which is then a string, evaluated only when the value is needed.
    Template(TemplateString),
}

/// An [`Assignment`] as the document holds it, with its source in the field of that name.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct AssignmentFields {
    path: ConfigPath,
    value: Option<DataValue>,
    expression: Option<TypedExpression>,
    template: Option<TemplateString>,
}

impl TryFrom<AssignmentFields> for Assignment {
    type Error = &'static str;

    fn try_from(fields: AssignmentFields) -> Result<Self, Self::Error> {
        let source = match (fields.value, fields.expression, fields.template) {
            (Some(value), None, None) => AssignmentSource::Value(value),
            (None, Some(expression), None) => AssignmentSource::Expression(expression),
            (None, None, Some(template)) => AssignmentSource::Template(template),
            _ => return Err("an assignment has one value, expression, or template"),
        };
        Ok(Self {
            path: fields.path,
            source,
        })
    }
}

/// The object keys that lead from the top of a file to a value, each one literal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub(crate) struct ConfigPath(Vec<String>);

impl ConfigPath {
    pub fn keys(&self) -> &[String] {
        &self.0
    }

    /// Whether this path names `other`'s value or an object that holds it.
    pub fn leads_to(&self, other: &Self) -> bool {
        other.0.starts_with(&self.0)
    }
}

/// The path as a manifest writes it, as one dotted key. A key holding a `.` has quotes there.
impl fmt::Display for ConfigPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&dotted_key(&self.0))
    }
}

impl From<&[String]> for ConfigPath {
    fn from(keys: &[String]) -> Self {
        Self(keys.to_vec())
    }
}
