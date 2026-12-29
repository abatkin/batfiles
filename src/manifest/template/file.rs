//! Render a whole text file from a repository template: `${...}` interpolations, conditionals,
//! and loops over structured data, in the [scope](super::TemplateScope) an inline template on
//! the same record would see.

use std::path::{Path, PathBuf};

use simple_expressions::parser::ParseOptions;
use simple_expressions::template::{BlockTemplate, EvalLimits};
use simple_expressions::types::error::{Error as ExpressionError, ErrorKind};

use super::{TemplateScope, render};
use crate::error::Error;
use crate::manifest::condition::{self, COERCIONS, Position};
use crate::output::escape_controls;

/// How many `if` and `for` blocks may enclose one another.
const MAX_BLOCK_DEPTH: usize = 256;
/// How many times loop bodies may run in one render, over every loop.
const MAX_ITERATIONS: usize = 100_000;
/// How much UTF-8 text one render may produce, literal text included. Each interpolation is
/// rendered in full before it is counted.
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// The byte-order mark some editors start a UTF-8 file with.
const BOM: char = '\u{feff}';

/// A template file's body, parsed. Errors name the file, line, and column. A syntax error's
/// message may quote the part of the body it is about; no error shows a value the body read.
#[derive(Debug)]
pub(crate) struct FileTemplate {
    path: PathBuf,
    /// Whether the file starts with a [`BOM`], which is no part of `template`: a directive after
    /// one still stands alone on its line, and columns count from the text.
    bom: bool,
    template: BlockTemplate,
}

impl FileTemplate {
    /// Parse `source`, the text of the file at `path`. Fails with [`Error::TemplateFile`] if any
    /// branch does not parse, or reads `vars` other than by name.
    pub fn parse(path: &Path, source: &str) -> Result<Self, Error> {
        let (bom, source) = match source.strip_prefix(BOM) {
            Some(text) => (true, text),
            None => (false, source),
        };
        let options = ParseOptions::default().with_max_block_depth(MAX_BLOCK_DEPTH);
        let template = BlockTemplate::parse_with(source, &options)
            .map_err(|error| failure(path, INVALID, position(&error), syntax(&error)))?;
        let unnamed = condition::unnamed_vars(template.references())
            .map(|reference| Position::at(source, reference.root_span().start));
        if let Some(position) = unnamed {
            let message = format!("`vars` {}", condition::VARS_NEEDS_A_NAME);
            return Err(failure(path, INVALID, position, message));
        }
        let limits = EvalLimits::default()
            .with_max_iterations(MAX_ITERATIONS)
            .with_max_output_bytes(MAX_OUTPUT_BYTES - if bom { BOM.len_utf8() } else { 0 });
        Ok(Self {
            path: path.to_path_buf(),
            bom,
            template: template.with_limits(limits),
        })
    }

    /// The rendered text, evaluated in `scope`, after the file's byte-order mark if it has one. A
    /// branch not taken reads nothing. Fails with [`Error::TemplateFile`], producing no text.
    pub(super) fn render(&self, scope: &TemplateScope<'_, '_>) -> Result<String, Error> {
        let mut text = self
            .template
            .evaluate_rendered(scope, &COERCIONS, render)
            .map_err(|error| {
                let message = scope.bindings.eval_error(&error).to_string();
                failure(&self.path, UNRENDERED, position(&error), message)
            })?;
        if self.bom {
            text.insert(0, BOM);
        }
        Ok(text)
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

/// The parser's message for `error`, on one line and without its source snippet. It may quote
/// what the author wrote where the error is.
fn syntax(error: &ExpressionError) -> String {
    match error.kind() {
        ErrorKind::Parse(message) => escape_controls(message),
        _ => condition::UNPARSEABLE.to_owned(),
    }
}

#[cfg(test)]
mod tests;
