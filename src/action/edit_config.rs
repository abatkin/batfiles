//! `edit-config`: assign values at chosen paths in a structured file, changing only the bytes
//! that hold them. See [`edit-config`](../../docs/actions/edit-config.md).

mod braces;
mod document;
mod json;
mod toml;
mod yaml;

use thiserror::Error;

use self::document::{Change, Document};
use crate::error::Error;
use crate::filesystem::install::{self, SeedOutcome};
use crate::manifest::actions::EditConfigAction;
use crate::manifest::assignment::{AssignmentSource, ConfigFormat, ConfigPath};
use crate::manifest::check::ValueRule;
use crate::manifest::data::DataValue;
use crate::manifest::template::Resolver;
use crate::run::context::RunContext;

/// Carry out one `edit-config` action. Every value is worked out, and the whole edited text built
/// and read back, before anything is written.
pub(super) fn edit_config(
    action: &EditConfigAction,
    fields: &Resolver<'_, '_>,
    context: &RunContext,
) -> Result<SeedOutcome, Error> {
    let dest = context.destination(&fields.field("dest", &action.dest, ValueRule::Destination)?);
    let refused = |source| Error::Edit {
        path: dest.clone(),
        source: Box::new(source),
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
            let value = match source {
                AssignmentSource::Value(value) => value.clone(),
                AssignmentSource::Expression(expression) => {
                    fields.value("expression", expression)?
                }
                AssignmentSource::Template(template) => {
                    let text = fields.field("template", template, ValueRule::Text)?;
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
            context.reporter().detail(1, &format!("{verb} {path}"));
        }
    }
    Ok(outcome)
}

/// Why a file cannot be edited. Messages follow "cannot edit <path>: " and name positions and
/// declared paths, never anything the file or a value holds.
#[derive(Debug, Error)]
pub(crate) enum EditError {
    #[error(
        "its name does not end in `.json`, `.jsonc`, `.toml`, `.yaml`, or `.yml`; name its \
         format with `format`"
    )]
    FormatUnknown,

    #[error("it is not UTF-8 text, from byte offset {offset}")]
    NotText { offset: usize },

    #[error(
        "it is not valid {format} at line {line}, column {column}{}",
        if *.comments { "; for a file with comments or trailing commas, set `format = \"jsonc\"`" } else { "" }
    )]
    Malformed {
        format: ConfigFormat,
        line: usize,
        column: usize,
        /// Whether the text is JSON apart from what JSONC adds.
        comments: bool,
    },

    #[error("it has {what} at line {line}, which `edit-config` does not edit around")]
    Unsupported { what: &'static str, line: usize },

    #[error("it does not hold an object at its top level")]
    RootNotAnObject,

    #[error("`{path}` leads through `{at}`, which is not an object")]
    NotAnObject { path: ConfigPath, at: ConfigPath },

    #[error("it writes the key `{at}` more than once, so what `{path}` names is ambiguous")]
    RepeatedKey { path: ConfigPath, at: ConfigPath },

    #[error("it writes the key `{at}` unquoted, which YAML does not read as a string")]
    KeyNotAString { at: ConfigPath },

    #[error("`{path}` cannot be assigned without rewriting other settings: {why}")]
    NotSeparable { path: ConfigPath, why: &'static str },

    #[error("the edit would change more than the assigned values")]
    NotIsolated,
}
