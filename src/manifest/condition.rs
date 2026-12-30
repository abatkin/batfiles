//! Parse and evaluate `when`/`unless` conditions using [Batfiles truthiness
//! rules](../../docs/variables.md#conditions). Bare identifiers require declared variables
//! with values; missing namespace keys return empty strings. Evaluation uses inputs captured by
//! [`HostNamespaces::capture`] and performs no I/O.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::rc::Rc;

use serde::Deserialize;
use simple_expressions::evaluator::{Evaluator, VariableResolver};
use simple_expressions::parser::parse_expression;
use simple_expressions::types::coerce::{Coercions, Number, STANDARD};
use simple_expressions::types::error::{
    Error as ExpressionError, ErrorKind, Location, Result as ExpressionResult,
};
use simple_expressions::types::expression::Expression;
use simple_expressions::types::object::Object;
use simple_expressions::types::primitive::Primitive;
use simple_expressions::types::reference::{Accessor, Reference};
use simple_expressions::types::value::Value;

use crate::env::Environment;
use crate::manifest::file::ManifestFormat;
use crate::output::{Reporter, escape_controls, quoted_value};
use crate::vars::scope::{NoValue, VarScope};

/// The reserved namespace of host facts.
const FACTS: &str = "facts";
/// The reserved namespace of host environment variables.
const ENV: &str = "env";
/// Reserved namespace for user variables; missing keys and variables with no value return empty
/// strings.
const VARS: &str = "vars";
/// Reserved namespace for structured data; a missing key is an evaluation error.
const DATA: &str = "data";

/// A condition, parsed as it is read. A condition that does not parse is kept with its error,
/// so that manifest validation can report it with the record that holds it.
#[derive(Clone, Deserialize)]
#[serde(from = "String")]
pub(crate) struct Condition {
    source: String,
    parsed: Result<Expression, SyntaxError>,
}

impl Condition {
    /// Parse a condition, returning an error for invalid syntax.
    #[cfg(test)]
    pub fn new(source: &str) -> Result<Self, SyntaxError> {
        let condition = Self::from(source.to_owned());
        condition.syntax().map_err(SyntaxError::clone)?;
        Ok(condition)
    }

    /// The condition exactly as written, whitespace and quote style included.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Why the condition does not parse, if it does not.
    pub fn syntax(&self) -> Result<(), &SyntaxError> {
        self.parsed.as_ref().map(|_| ())
    }

    /// The variables the condition reads by name, sorted. `env`, `facts`, and `data` are not
    /// variables.
    /// None if it does not parse.
    pub fn variables(&self) -> BTreeSet<&str> {
        self.parsed
            .iter()
            .flat_map(Expression::references)
            .filter_map(|reference| variable(&reference))
            .collect()
    }

    /// Whether the condition holds against `bindings`.
    pub fn holds(&self, bindings: &Bindings<'_>) -> Result<bool, EvalError> {
        eval(self, bindings)
    }
}

/// Two conditions are equal when they are written alike.
impl PartialEq for Condition {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Condition {}

impl From<String> for Condition {
    fn from(source: String) -> Self {
        let parsed = parse("condition", &source);
        Self { source, parsed }
    }
}

/// Parse `source`, a `what`, refusing the reads of `vars` that [`check_vars`] does.
pub(super) fn parse(what: &'static str, source: &str) -> Result<Expression, SyntaxError> {
    let expression =
        parse_expression(source).map_err(|error| SyntaxError::new(what, source, &error))?;
    check_vars(what, source, expression.references())?;
    Ok(expression)
}

/// Refuse the first reference among `references`, found in `source`, a `what`, that reads
/// `vars` other than as `vars.<name>` or `vars['<name>']`: indexed by an expression or an
/// integer, or used as a value. Every read of a variable then names it in the text.
pub(super) fn check_vars<'a>(
    what: &'static str,
    source: &str,
    references: impl IntoIterator<Item = Reference<'a>>,
) -> Result<(), SyntaxError> {
    match unnamed_vars(references) {
        Some(reference) => Err(SyntaxError::unnamed_vars(
            what,
            source,
            reference.span(),
            reference.root_span().start,
        )),
        None => Ok(()),
    }
}

/// The first of `references` that reads `vars` without naming a variable.
pub(super) fn unnamed_vars<'a>(
    references: impl IntoIterator<Item = Reference<'a>>,
) -> Option<Reference<'a>> {
    references
        .into_iter()
        .find(|reference| reference.root() == VARS && variable(reference).is_none())
}

/// What a read of `vars` that names no variable did wrong, following how it was written.
pub(super) const VARS_NEEDS_A_NAME: &str = "must name a variable: write `vars.<name>` or \
     `vars['<name>']`; `vars` cannot be indexed by an expression or used as a value";

/// The variable `reference` reads by name: the name after `vars`, or a bare name. `None` for
/// `env`, `facts`, and `data`, and for `vars` not followed by a name, which [`check_vars`]
/// refuses.
pub(super) fn variable<'a>(reference: &Reference<'a>) -> Option<&'a str> {
    match reference.root() {
        ENV | FACTS | DATA => None,
        VARS => match reference.path().first() {
            Some(Accessor::Member(name) | Accessor::Key(name)) => Some(name),
            _ => None,
        },
        name => Some(name),
    }
}

/// Debug output shows the original condition text.
impl fmt::Debug for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Condition").field(&self.source).finish()
    }
}

/// A condition and whether true (`when`) or false (`unless`) admits the record.
/// Evaluation failures exclude the record in either case.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Gate<'a> {
    When(&'a Condition),
    Unless(&'a Condition),
}

impl<'a> Gate<'a> {
    /// Construct a gate from mutually exclusive fields, or `None` if both are absent.
    /// Callers must reject records declaring both fields during document validation.
    pub fn from_fields(when: Option<&'a Condition>, unless: Option<&'a Condition>) -> Option<Self> {
        when.map(Self::When).or_else(|| unless.map(Self::Unless))
    }

    /// Check the two fields of one record: at most one is written, and it parses.
    pub(super) fn check(
        when: Option<&'a Condition>,
        unless: Option<&'a Condition>,
    ) -> Result<(), GateFault<'a>> {
        if when.is_some() && unless.is_some() {
            return Err(GateFault::Both);
        }
        match Self::from_fields(when, unless) {
            Some(gate) => gate
                .condition()
                .syntax()
                .map_err(|error| GateFault::Syntax(gate.field(), error)),
            None => Ok(()),
        }
    }

    /// Return `None` if the gate admits the record, otherwise its exclusion.
    /// Evaluation failures also exclude the record. `consequence` supplies an optional
    /// description of the skipped work for the failure diagnostic.
    pub fn exclusion(
        self,
        bindings: &Bindings<'_>,
        consequence: Option<&str>,
    ) -> Option<Exclusion> {
        match self.admits(bindings) {
            Ok(true) => None,
            Ok(false) => Some(Exclusion::Deliberate(self.exclusion_reason())),
            Err(error) => Some(Exclusion::EvaluationFailed(
                self.evaluation_failure_reason(consequence, &error),
            )),
        }
    }

    /// Evaluate whether the condition admits the record.
    fn admits(self, bindings: &Bindings<'_>) -> Result<bool, EvalError> {
        match self {
            Self::When(condition) => eval(condition, bindings),
            Self::Unless(condition) => Ok(!eval(condition, bindings)?),
        }
    }

    /// Describe why a closed gate excludes its record, quoting the condition.
    /// The caller must have established that the gate is closed.
    pub fn exclusion_reason(self) -> String {
        let verdict = match self {
            Self::When(_) => "false",
            Self::Unless(_) => "true",
        };
        format!(
            "{} {} is {verdict}",
            self.field(),
            quoted_value(self.condition().source())
        )
    }

    /// Format an evaluation failure with the condition and optional consequence.
    fn evaluation_failure_reason(self, consequence: Option<&str>, error: &EvalError) -> String {
        let condition = quoted_value(self.condition().source());
        let consequence = consequence.map_or_else(String::new, |what| format!(", so {what}"));
        format!(
            "{} {condition} cannot be evaluated{consequence}: {error}",
            self.field()
        )
    }

    /// The condition field name: `when` or `unless`.
    fn field(self) -> &'static str {
        match self {
            Self::When(_) => "when",
            Self::Unless(_) => "unless",
        }
    }

    /// The condition itself, whichever field carried it.
    fn condition(self) -> &'a Condition {
        match self {
            Self::When(condition) | Self::Unless(condition) => condition,
        }
    }
}

/// What is wrong with a record's `when` and `unless`.
#[derive(Debug)]
pub(super) enum GateFault<'a> {
    /// Both are written.
    Both,
    /// The one of this name does not parse.
    Syntax(&'static str, &'a SyntaxError),
}

/// A reason to skip a record, classified for verbose output or a warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Exclusion {
    /// An explicit disable, run-only skip, or condition that excludes the record.
    Deliberate(String),
    /// A condition evaluation failure that excludes the record.
    EvaluationFailed(String),
    /// A permission the record needs and does not have.
    NotPermitted(String),
}

impl Exclusion {
    /// Report caller-supplied wording at `-v` for expected exclusions, or as a
    /// warning at every verbosity for evaluation failures and missing permissions.
    pub fn report(&self, reporter: &Reporter, message: &str) {
        match self {
            Self::Deliberate(_) => reporter.detail(1, message),
            Self::EvaluationFailed(_) | Self::NotPermitted(_) => reporter.warn(message),
        }
    }

    /// Report an action or remote exclusion with its heading and reason, at the
    /// severity [`Self::report`] gives it.
    pub fn report_heading(&self, reporter: &Reporter, heading: &str) {
        let reason = self.reason();
        let message = match self {
            Self::Deliberate(_) | Self::NotPermitted(_) => format!("{heading} - skipped: {reason}"),
            Self::EvaluationFailed(_) => format!("{heading}: {reason}"),
        };
        self.report(reporter, &message);
    }

    /// The reason, for a caller composing the line that names the record.
    pub fn reason(&self) -> &str {
        match self {
            Self::Deliberate(reason)
            | Self::EvaluationFailed(reason)
            | Self::NotPermitted(reason) => reason,
        }
    }
}

/// A condition or template parse error, formatted on one line without a caret diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyntaxError {
    /// What the text was meant to be: `condition` or `template`.
    what: &'static str,
    candidate: String,
    /// Parser error position, if available.
    position: Option<Position>,
    message: String,
}

/// Where within a condition or template an error is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Position {
    /// One-based line number within the text.
    pub line: usize,
    /// 1-based, in characters.
    pub column: usize,
}

impl Position {
    /// The position of byte `offset`, a character boundary, in `text`.
    pub(super) fn at(text: &str, offset: usize) -> Self {
        let before = &text[..offset];
        let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
        Self {
            line: before.matches('\n').count() + 1,
            column: before[line_start..].chars().count() + 1,
        }
    }
}

/// Where the library located an error, without its source snippet.
impl From<&Location> for Position {
    fn from(location: &Location) -> Self {
        Self {
            line: location.line,
            column: location.column,
        }
    }
}

/// `line L, character C`, or `character C` on the first line.
impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self { line, column } if *line > 1 => write!(f, "line {line}, character {column}"),
            Self { column, .. } => write!(f, "character {column}"),
        }
    }
}

impl SyntaxError {
    /// A read of `vars`, written as `span` in `candidate`, a `what`, that does not name a
    /// variable. The position is that of `vars` itself, which starts at byte `start`.
    fn unnamed_vars(what: &'static str, candidate: &str, span: Range<usize>, start: usize) -> Self {
        let position = Position::at(candidate, start);
        let message = format!(
            "`{}` {VARS_NEEDS_A_NAME}",
            escape_controls(&candidate[span])
        );
        Self {
            what,
            candidate: candidate.to_owned(),
            position: Some(position),
            message,
        }
    }

    /// The parse `error` in `candidate`, which was meant to be a `what`.
    pub(super) fn new(what: &'static str, candidate: &str, error: &ExpressionError) -> Self {
        // The parser's message can quote the input, control characters included.
        let message = match error.kind() {
            ErrorKind::Parse(message) => escape_controls(message),
            _ => UNPARSEABLE.to_owned(),
        };
        Self {
            what,
            candidate: candidate.to_owned(),
            position: error.location().map(Position::from),
            message,
        }
    }
}

/// The message for a parse failure of a kind batfiles does not know.
pub(super) const UNPARSEABLE: &str = "it cannot be parsed";

impl SyntaxError {
    /// The failure without the text it was found in: `is not a valid <what>: <message>`, with
    /// its position.
    pub(crate) fn problem(&self) -> String {
        let Self {
            what,
            message,
            position,
            ..
        } = self;
        match position {
            Some(position) => format!("is not a valid {what}: {message} at {position}"),
            None => format!("is not a valid {what}: {message}"),
        }
    }
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Escape the text so embedded newlines cannot alter the enclosing TOML diagnostic.
        write!(f, "{} {}", quoted_value(&self.candidate), self.problem())
    }
}

impl std::error::Error for SyntaxError {}

/// Host facts and environment values captured once per invocation for condition evaluation. See
/// [host facts](../../docs/environment.md#host-facts). Clones share what was captured.
#[derive(Clone)]
pub(crate) struct HostNamespaces {
    facts: Value,
    env: Value,
    /// The facts `facts` reads, by name.
    captured: Rc<BTreeMap<String, String>>,
}

impl HostNamespaces {
    /// Build both namespaces from the [host facts](crate::facts::capture) and the
    /// [`Environment`] captured at startup.
    pub fn capture(environment: &Environment) -> Self {
        let captured = Rc::new(crate::facts::capture());
        let facts = Rc::clone(&captured);
        let entries = environment.entries();
        Self {
            facts: Namespace::value(FACTS, move |key| lookup(&facts, key)),
            env: Namespace::value(ENV, move |key| lookup(&entries, key)),
            captured,
        }
    }

    /// The host facts captured, by name.
    pub fn facts(&self) -> &BTreeMap<String, String> {
        &self.captured
    }
}

/// Variable scope and captured host namespaces used to evaluate conditions, and the variables
/// read through them.
pub(crate) struct Bindings<'a> {
    scope: Rc<VarScope>,
    /// The captured `facts` and `env` namespaces.
    host: &'a HostNamespaces,
    /// The `vars` namespace, backed by the same scope as bare-identifier lookup.
    vars_namespace: Value,
    /// Each name read by bare name or through `vars`, shared with the `vars` namespace.
    reads: Rc<RefCell<BTreeSet<String>>>,
}

impl<'a> Bindings<'a> {
    /// Bind variables and captured host namespaces for evaluation.
    /// Bare identifiers and the `vars` namespace share the same variable scope.
    pub fn new(scope: &Rc<VarScope>, host: &'a HostNamespaces) -> Self {
        let reads: Rc<RefCell<BTreeSet<String>>> = Rc::default();
        let vars_scope = Rc::clone(scope);
        let vars_reads = Rc::clone(&reads);
        Self {
            scope: Rc::clone(scope),
            host,
            vars_namespace: Namespace::value(VARS, move |key| {
                vars_reads.borrow_mut().insert(key.to_owned());
                vars_scope
                    .lookup(key)
                    .and_then(Result::ok)
                    .unwrap_or_default()
            }),
            reads,
        }
    }

    /// Every variable name read through these bindings so far, by bare name or through `vars`,
    /// declared or not. `facts`, `env`, `vars`, and `data` themselves are not variables.
    pub fn reads(&self) -> BTreeSet<String> {
        self.reads.borrow().clone()
    }

    /// The format of the leaf's manifest, or `None` if this evaluation leaves it out.
    pub(super) fn leaf_manifest(&self) -> Option<ManifestFormat> {
        self.scope.leaf_manifest()
    }

    /// Classify an evaluator error raised against these bindings: a bare name that is declared
    /// but has no value is [`EvalError::NoValue`], not [`EvalError::Undeclared`].
    pub(super) fn eval_error(&self, error: &ExpressionError) -> EvalError {
        match error.kind() {
            ErrorKind::ResolveFailed(name) => match self.scope.no_value(name) {
                Some(reason) => EvalError::NoValue {
                    name: name.clone(),
                    reason,
                },
                None => EvalError::Undeclared {
                    name: name.clone(),
                    leaf: self.leaf_manifest(),
                },
            },
            _ => EvalError::from_expression(error),
        }
    }
}

/// Resolve reserved namespaces and declared variables with values; return `None` for undeclared
/// names and for variables with no value.
impl VariableResolver for Bindings<'_> {
    fn resolve(&self, name: &str) -> Option<Value> {
        match name {
            FACTS => Some(self.host.facts.clone()),
            ENV => Some(self.host.env.clone()),
            VARS => Some(self.vars_namespace.clone()),
            DATA => Some(self.scope.data().namespace()),
            // `None` becomes the evaluator's `ResolveFailed`, which [`Bindings::eval_error`]
            // classifies.
            _ => {
                self.reads.borrow_mut().insert(name.to_owned());
                match self.scope.lookup(name)? {
                    Ok(value) => Some(string(value)),
                    Err(_) => None,
                }
            }
        }
    }
}

/// A string-valued namespace supporting member and index lookup. Missing keys return empty
/// strings. The lookup closure must have a `'static` lifetime.
struct Namespace {
    /// The namespace's own name, which is what a type error reports.
    name: &'static str,
    lookup: Box<dyn Fn(&str) -> String>,
}

impl Namespace {
    fn value(name: &'static str, lookup: impl Fn(&str) -> String + 'static) -> Value {
        Value::Object(Rc::new(Self {
            name,
            lookup: Box::new(lookup),
        }))
    }
}

impl Object for Namespace {
    fn type_name(&self) -> &'static str {
        self.name
    }

    /// Look up a member, returning an empty string if it is absent.
    fn get_member(&self, name: &str) -> ExpressionResult<Value> {
        Ok(string((self.lookup)(name)))
    }

    fn get_key_value(&self, key: &str) -> ExpressionResult<Value> {
        Ok(string((self.lookup)(key)))
    }

    // Keep the default `as_bool`: namespace objects must fail boolean conversion.

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// One entry of a captured map, or the empty string.
fn lookup(entries: &BTreeMap<String, String>, key: &str) -> String {
    entries.get(key).cloned().unwrap_or_default()
}

fn string(text: String) -> Value {
    Value::Primitive(Primitive::Str(text))
}

/// Boolean conversion for condition results and logical operands. Accept booleans, numbers
/// (zero is false), and the strings `true`, `1`, `yes`, `on`, `false`, `0`, `no`, `off`, and
/// empty. Reject other values without disclosing them. Arithmetic and comparisons use the
/// evaluator's standard rules.
pub(super) struct BatfilesCoercions;

/// Shared boolean-conversion policy.
pub(super) static COERCIONS: BatfilesCoercions = BatfilesCoercions;

impl Coercions for BatfilesCoercions {
    fn to_bool(&self, value: &Value) -> ExpressionResult<bool> {
        match value {
            Value::Primitive(Primitive::Bool(boolean)) => Ok(*boolean),
            Value::Primitive(Primitive::Int(int)) => Ok(*int != 0),
            Value::Primitive(Primitive::Float(float)) => Ok(*float != 0.0),
            Value::Primitive(Primitive::Str(text)) => match text.as_str() {
                "true" | "1" | "yes" | "on" => Ok(true),
                "false" | "0" | "no" | "off" | "" => Ok(false),
                _ => Err(ErrorKind::Custom(NOT_BOOLEAN.to_owned()).into()),
            },
            Value::Object(_) => Err(ErrorKind::Custom(NOT_BOOLEAN.to_owned()).into()),
        }
    }

    /// Use the evaluator's standard numeric conversions.
    fn to_number(&self, value: &Value) -> ExpressionResult<Number> {
        STANDARD.to_number(value)
    }
}

/// How a condition reading a variable that holds `text` would take it: `None` when `text` is
/// outside the truthiness table, which is an evaluation failure.
pub(crate) fn truthiness(text: &str) -> Option<bool> {
    COERCIONS.to_bool(&string(text.to_owned())).ok()
}

/// Diagnostic for unsupported boolean values. Never include the value, which may contain
/// secrets.
const NOT_BOOLEAN: &str = "a value in it is not a boolean. Write a comparison, \
     such as `profile == 'personal'`, or use one of true, false, 1, 0, yes, no, on, or off";

/// Evaluate one condition against one set of bindings. [`Gate::admits`] applies
/// `when` or `unless` to the result.
fn eval(condition: &Condition, bindings: &Bindings<'_>) -> Result<bool, EvalError> {
    // Manifest validation refuses a condition that does not parse before any evaluation.
    let expr = condition
        .parsed
        .as_ref()
        .map_err(|error| EvalError::Failed {
            message: error.problem(),
        })?;
    let evaluator = Evaluator::new_with_coercions(bindings, &COERCIONS);
    let value = evaluator
        .evaluate(expr)
        .map_err(|error| bindings.eval_error(&error))?;

    // The same policy the evaluator applies inside `!`, `&&`, and `||`.
    COERCIONS.to_bool(&value).map_err(|_| EvalError::NotBoolean)
}

/// Condition evaluation failures. Messages omit the condition text;
/// [`Gate::evaluation_failure_reason`] adds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EvalError {
    /// A bare identifier that no layer declares. The leaf's manifest, in the format `leaf`, could
    /// declare it, unless this evaluation leaves that manifest out.
    Undeclared {
        name: String,
        leaf: Option<ManifestFormat>,
    },
    /// A bare identifier whose winning declaration has no value, and why: a reason that names
    /// variables, never values.
    NoValue { name: String, reason: NoValue },
    /// The condition's own value is outside the truthiness table.
    NotBoolean,
    /// Any other evaluator error, such as a divide by zero, an index out of
    /// bounds, or a truthiness failure inside an operator. The message names
    /// no value computed at run time.
    Failed { message: String },
}

impl EvalError {
    /// Describe an evaluator error other than an unresolved name, which only
    /// [`Bindings::eval_error`] can classify. A key, index, or operand computed at run time may
    /// come from a variable or the host environment, so the message never carries one.
    fn from_expression(error: &ExpressionError) -> Self {
        let kind = error.kind();
        let message = match kind {
            // Batfiles and the evaluator build these from fixed text.
            ErrorKind::Custom(message) => message.clone(),
            // An entry of a dictionary, unlike one of a namespace, is not a member.
            ErrorKind::UnknownMember { type_name, member } if type_name == "dict" => {
                format!("{kind}; write `['{member}']` to read a dictionary's entry")
            }
            // These name only types, operators, members written in the expression, and what
            // can be iterated. The kind's own message omits the location and source snippet.
            ErrorKind::NotCallable
            | ErrorKind::TypeMismatch(_)
            | ErrorKind::NotCoercible { .. }
            | ErrorKind::DivideByZero
            | ErrorKind::IntegerOverflow { .. }
            | ErrorKind::UnknownMember { .. }
            | ErrorKind::NotIterable(_) => kind.to_string(),
            ErrorKind::LimitExceeded(_) => format!("{kind}; {RENDER_LIMITS}"),
            ErrorKind::NoSuchKey(_) => NO_SUCH_KEY.to_owned(),
            ErrorKind::IndexOutOfBounds { .. } => INDEX_OUT_OF_RANGE.to_owned(),
            ErrorKind::NotIndexable(_) => NOT_INDEXABLE.to_owned(),
            // An error kind this list does not know may carry a value.
            _ => UNKNOWN_FAILURE.to_owned(),
        };
        Self::Failed { message }
    }
}

/// The fixed budgets of one rendered template file.
const RENDER_LIMITS: &str =
    "a template file may run 100,000 loop iterations and produce 16 MiB of text in all";
const NO_SUCH_KEY: &str = "a dictionary has no entry for the key looked up in it";
const INDEX_OUT_OF_RANGE: &str = "a list index is out of range";
const NOT_INDEXABLE: &str =
    "a value is indexed by something other than a string or integer, or cannot be indexed";
const UNKNOWN_FAILURE: &str = "the expression could not be evaluated";

/// Format the failure reason without the condition or field name.
impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // Identifier syntax excludes characters that would need diagnostic escaping.
            Self::Undeclared { name, leaf } => {
                write!(f, "`{name}` is not declared. ")?;
                match leaf {
                    Some(format) => {
                        let declaration = match format {
                            ManifestFormat::Native => format!("{name}: false"),
                            ManifestFormat::Toml => format!("{name} = \"false\""),
                        };
                        let file = format.file_name();
                        write!(f, "Add `{declaration}` to [vars] in {file}, run")?;
                    }
                    None => f.write_str("Run")?,
                }
                write!(
                    f,
                    " `batfiles vars set {name} <value>`, or write `vars.{name}` if the variable is \
                     meant to be optional"
                )
            }
            Self::NoValue { name, reason } => write!(
                f,
                "`{name}` has no value ({reason}); write `vars.{name}` to read it as empty"
            ),
            Self::NotBoolean => f.write_str(NOT_BOOLEAN),
            Self::Failed { message } => f.write_str(message),
        }
    }
}

#[cfg(test)]
mod tests;
