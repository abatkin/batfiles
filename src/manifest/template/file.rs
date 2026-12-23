//! Render a whole text file from a repository template: `${...}` interpolations, conditionals,
//! and loops over structured data, in the [scope](super::TemplateScope) an inline template on
//! the same record would see.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use simple_expressions::parser::ParseOptions;
use simple_expressions::template::{BlockTemplate, EvalLimits};
use simple_expressions::types::error::{Error as ExpressionError, ErrorKind};

use super::{EnvAccess, TemplateScope, render};
use crate::error::Error;
use crate::manifest::condition::{self, Bindings, COERCIONS, Position};

/// How many `if` and `for` blocks may enclose one another.
const MAX_BLOCK_DEPTH: usize = 256;
/// How many times loop bodies may run in one render, over every loop.
const MAX_ITERATIONS: usize = 100_000;
/// How much UTF-8 text one render may produce, literal text included. Each interpolation is
/// rendered in full before it is counted.
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// A template file's body, parsed. Errors name the file, line, and column, and quote neither
/// the body nor any value.
#[derive(Debug)]
pub(crate) struct FileTemplate {
    path: PathBuf,
    template: BlockTemplate,
}

impl FileTemplate {
    /// Parse `source`, the text of the file at `path`. Fails with [`Error::TemplateFile`] if any
    /// branch does not parse, or reads `vars` other than by name.
    pub fn parse(path: &Path, source: &str) -> Result<Self, Error> {
        let options = ParseOptions::default().with_max_block_depth(MAX_BLOCK_DEPTH);
        let template = BlockTemplate::parse_with(source, &options)
            .map_err(|error| failure(path, INVALID, position(&error), syntax(source, &error)))?;
        let unnamed = condition::unnamed_vars(template.references())
            .map(|reference| Position::at(source, reference.root_span().start));
        if let Some(position) = unnamed {
            let message = format!("`vars` {}", condition::VARS_NEEDS_A_NAME);
            return Err(failure(path, INVALID, position, message));
        }
        let limits = EvalLimits::default()
            .with_max_iterations(MAX_ITERATIONS)
            .with_max_output_bytes(MAX_OUTPUT_BYTES);
        Ok(Self {
            path: path.to_path_buf(),
            template: template.with_limits(limits),
        })
    }

    /// The variables the body reads by name in any branch, sorted, leaving out names its loops
    /// bind where they bind them. `env`, `facts`, and `data` are not variables.
    pub fn variables(&self) -> BTreeSet<&str> {
        self.template
            .references()
            .filter_map(|reference| condition::variable(&reference))
            .collect()
    }

    /// The rendered text, reading `env` as `env` permits. A branch not taken reads nothing.
    /// Fails with [`Error::TemplateFile`], producing no text.
    pub fn render(&self, bindings: &Bindings<'_>, env: EnvAccess<'_>) -> Result<String, Error> {
        let scope = TemplateScope::new(bindings, env);
        self.template
            .evaluate_rendered(&scope, &COERCIONS, render)
            .map_err(|error| {
                let message = bindings.eval_error(&error).to_string();
                failure(&self.path, UNRENDERED, position(&error), message)
            })
    }
}

/// What went wrong with the file, as [`Error::TemplateFile`] says it.
const INVALID: &str = "is not a valid template";
const UNRENDERED: &str = "cannot be rendered";

fn failure(path: &Path, problem: &'static str, position: Position, message: String) -> Error {
    Error::TemplateFile {
        path: path.to_path_buf(),
        problem,
        line: position.line,
        column: position.column,
        message,
    }
}

/// Where in the whole file `error` is. Parsing and evaluating locate every error.
fn position(error: &ExpressionError) -> Position {
    error
        .location()
        .map_or(Position { line: 1, column: 1 }, Position::from)
}

/// The parser's message for `error` in `source`. It quotes a misplaced directive in full, which
/// is cut to its keyword.
fn syntax(source: &str, error: &ExpressionError) -> String {
    let ErrorKind::Parse(message) = error.kind() else {
        return condition::UNPARSEABLE.to_owned();
    };
    let directive = error
        .location()
        .and_then(|location| source.get(location.span()))
        .filter(|text| text.starts_with("{%"));
    let message = match directive {
        Some(directive) => {
            let keyword = directive
                .trim_start_matches("{%")
                .split(|character: char| !character.is_ascii_alphanumeric())
                .find(|word| !word.is_empty())
                .unwrap_or_default();
            message.replacen(directive, &format!("`{keyword}`"), 1)
        }
        None => message.clone(),
    };
    condition::escape_controls(&message)
}

#[cfg(test)]
mod tests;
