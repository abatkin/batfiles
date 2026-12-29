//! What an [`edit-config`](../../docs/actions/edit-config.md) action declares: the format of the
//! file it edits, and the values it assigns there.

use std::fmt;
use std::path::Path;

use serde::Deserialize;

use crate::manifest::data::DataValue;
use crate::manifest::file::ManifestFormat;
use crate::manifest::template::TemplateString;
use crate::manifest::template::typed::TypedExpression;
use crate::output::quoted_value;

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

/// One entry of `[[actions.values]]`. A validated one has a nonempty path and writes exactly one
/// of `value`, `expression`, and `template`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Assignment {
    /// The object keys that lead from the top of the file to the value, each one literal.
    pub path: ConfigPath,
    /// The value itself. `${...}` in a string is not a template.
    pub value: Option<DataValue>,
    /// An expression for the value, evaluated only when the value is needed.
    pub expression: Option<TypedExpression>,
    /// A template for the value, which is then a string, evaluated only when the value is needed.
    pub template: Option<TemplateString>,
}

/// Where an assignment's value comes from.
#[derive(Debug, Clone, Copy)]
pub(crate) enum AssignmentSource<'a> {
    Value(&'a DataValue),
    Expression(&'a TypedExpression),
    Template(&'a TemplateString),
}

impl Assignment {
    /// The one source the assignment writes, or `None` if it writes none or several.
    pub fn source(&self) -> Option<AssignmentSource<'_>> {
        match (&self.value, &self.expression, &self.template) {
            (Some(value), None, None) => Some(AssignmentSource::Value(value)),
            (None, Some(expression), None) => Some(AssignmentSource::Expression(expression)),
            (None, None, Some(template)) => Some(AssignmentSource::Template(template)),
            _ => None,
        }
    }

    /// The fields the assignment writes a source in, in the order documented.
    pub fn sources_written(&self) -> Vec<&'static str> {
        [
            ("value", self.value.is_some()),
            ("expression", self.expression.is_some()),
            ("template", self.template.is_some()),
        ]
        .into_iter()
        .filter_map(|(field, written)| written.then_some(field))
        .collect()
    }
}

/// Object keys leading to a value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub(crate) struct ConfigPath(Vec<String>);

impl ConfigPath {
    pub fn keys(&self) -> &[String] {
        &self.0
    }

    /// The path as a manifest in `format` writes it: the dotted key of a native assignment, or the
    /// array of a TOML one. Either way, a key holding a `.` is not mistaken for two.
    pub fn written_in(&self, format: ManifestFormat) -> String {
        match format {
            ManifestFormat::Native => dotted_key(&self.0),
            ManifestFormat::Toml => {
                let keys: Vec<String> = self.0.iter().map(|key| quoted_value(key)).collect();
                format!("[{}]", keys.join(", "))
            }
        }
    }

    /// Whether this path names `other`'s value or an object that holds it.
    pub fn leads_to(&self, other: &Self) -> bool {
        other.0.starts_with(&self.0)
    }
}

impl From<&[String]> for ConfigPath {
    fn from(keys: &[String]) -> Self {
        Self(keys.to_vec())
    }
}

/// `keys` as the native format writes them in one key, quoting each that needs it.
pub(crate) fn dotted_key(keys: &[impl AsRef<str>]) -> String {
    let keys: Vec<String> = keys
        .iter()
        .map(|key| match key.as_ref() {
            key if is_bare(key) => key.to_owned(),
            key => quoted_value(key),
        })
        .collect();
    keys.join(".")
}

/// Whether a dotted key can hold `key` without quotes.
fn is_bare(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}
