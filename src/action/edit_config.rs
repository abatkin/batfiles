//! `edit-config`: assign values at chosen paths in a structured file, changing only the bytes
//! that hold them. See [`edit-config`](../../docs/actions/edit-config.md).

mod braces;
mod document;
mod json;
mod toml;
mod yaml;

use std::borrow::Cow;

use self::document::{Change, Document};
use crate::error::Error;
use crate::filesystem::install::{self, SeedOutcome};
use crate::manifest::actions::EditConfigAction;
use crate::manifest::assignment::{AssignmentSource, ConfigFormat, ConfigPath};
use crate::manifest::check::ValueRule;
use crate::manifest::data::DataValue;
use crate::manifest::file::ManifestFormat;
use crate::manifest::template::Resolver;
use crate::run::context::RunContext;

/// Carry out one `edit-config` action. Every value is worked out, and the whole edited text built
/// and read back, before anything is written.
pub(super) fn edit_config(
    action: &EditConfigAction,
    declared_in: ManifestFormat,
    fields: &Resolver<'_, '_>,
    context: &RunContext,
) -> Result<SeedOutcome, Error> {
    let dest = context.destination(&fields.field("dest", &action.dest, ValueRule::Destination)?);
    let refused = |refusal| Error::Edit {
        path: dest.clone(),
        refusal: Box::new(refusal),
        manifest: declared_in,
    };
    let format = action
        .format
        .or_else(|| ConfigFormat::of(&dest))
        .ok_or_else(|| refused(EditError::FormatUnknown))?;
    let seeding = context.seeding(&action.trigger);
    let mut assigned = Vec::new();
    let outcome = install::edit_text(&dest, &seeding, |original| {
        let document = match original {
            Some(bytes) => Document::parse(format, bytes).map_err(refused)?,
            None => Document::vacant(format),
        };
        let mut changes = Vec::new();
        for assignment in &action.values {
            let path = &assignment.path;
            let present = document.get(path.keys()).map_err(refused)?.is_some();
            if present && !seeding.refresh_content {
                continue;
            }
            let source = assignment
                .source()
                .expect("a validated assignment has one source");
            // A native assignment has no field names: its author knows it by its key.
            let named = |field: &'static str| match declared_in {
                ManifestFormat::Native => {
                    Cow::Owned(format!("`{}`", path.written_in(ManifestFormat::Native)))
                }
                ManifestFormat::Toml => Cow::Borrowed(field),
            };
            let value = match source {
                AssignmentSource::Value(value) => value.clone(),
                AssignmentSource::Expression(expression) => {
                    fields.value(named("expression"), expression)?
                }
                AssignmentSource::Template(template) => {
                    let text = fields.field(named("template"), template, ValueRule::Text)?;
                    DataValue::String(text.into_owned())
                }
            };
            if !document.holds(path.keys(), &value) {
                assigned.push(path);
                changes.push(Change {
                    path: path.keys(),
                    value,
                });
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        document.with(&changes).map(Some).map_err(refused)
    })?;
    if outcome == SeedOutcome::Installed {
        let verb = match context.mode().writes() {
            true => "assigned",
            false => "would assign",
        };
        for path in assigned {
            let path = path.written_in(declared_in);
            context.reporter().detail(1, &format!("{verb} {path}"));
        }
    }
    Ok(outcome)
}

/// Why a file cannot be edited. Holds positions and declared paths, never anything the file or a
/// value holds.
#[derive(Debug)]
pub(crate) enum EditError {
    /// Its name has none of the extensions that name a format, and the action names none.
    FormatUnknown,
    /// It is not UTF-8.
    NotText {
        offset: usize,
    },
    Malformed {
        format: ConfigFormat,
        line: usize,
        column: usize,
        /// Whether the text is JSON apart from what JSONC adds.
        comments: bool,
    },
    /// It has something that `edit-config` does not edit around.
    Unsupported {
        what: &'static str,
        line: usize,
    },
    RootNotAnObject,
    NotAnObject {
        path: ConfigPath,
        at: ConfigPath,
    },
    RepeatedKey {
        path: ConfigPath,
        at: ConfigPath,
    },
    /// YAML reads an unquoted key such as `1` as something other than a string.
    KeyNotAString {
        at: ConfigPath,
    },
    NotSeparable {
        path: ConfigPath,
        why: &'static str,
    },
    /// The edit would change more than the assigned values.
    NotIsolated,
}

impl EditError {
    /// The refusal, to follow "cannot edit <path>: ", naming paths and fields as a manifest in
    /// `manifest` writes them.
    pub fn message(&self, manifest: ManifestFormat) -> String {
        let shown = |path: &ConfigPath| path.written_in(manifest);
        match self {
            Self::FormatUnknown => "its name does not end in `.json`, `.jsonc`, `.toml`, `.yaml`, \
                 or `.yml`; name its format with `format`"
                .to_owned(),
            Self::NotText { offset } => {
                format!("it is not UTF-8 text, from byte offset {offset}")
            }
            Self::Malformed {
                format,
                line,
                column,
                comments,
            } => {
                let remedy = match (comments, manifest) {
                    (false, _) => String::new(),
                    (true, ManifestFormat::Native) => jsonc_remedy("format=jsonc"),
                    (true, ManifestFormat::Toml) => jsonc_remedy("format = \"jsonc\""),
                };
                format!("it is not valid {format} at line {line}, column {column}{remedy}")
            }
            Self::Unsupported { what, line } => {
                format!("it has {what} at line {line}, which `edit-config` does not edit around")
            }
            Self::RootNotAnObject => "it does not hold an object at its top level".to_owned(),
            Self::NotAnObject { path, at } => format!(
                "`{}` leads through `{}`, which is not an object",
                shown(path),
                shown(at)
            ),
            Self::RepeatedKey { path, at } => format!(
                "it writes the key `{}` more than once, so what `{}` names is ambiguous",
                shown(at),
                shown(path)
            ),
            Self::KeyNotAString { at } => format!(
                "it writes the key `{}` unquoted, which YAML does not read as a string",
                shown(at)
            ),
            Self::NotSeparable { path, why } => format!(
                "`{}` cannot be assigned without rewriting other settings: {why}",
                shown(path)
            ),
            Self::NotIsolated => "the edit would change more than the assigned values".to_owned(),
        }
    }
}

fn jsonc_remedy(setting: &str) -> String {
    format!("; for a file with comments or trailing commas, set `{setting}`")
}
