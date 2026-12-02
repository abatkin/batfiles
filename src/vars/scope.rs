//! Resolve variable values and origins from manifest, machine, environment,
//! and CLI layers. Preserve shadowed declarations for provenance. A manifest's
//! values are templates or dynamic declarations; a scope resolves every winning
//! declaration when it is built, each once, in the order lookups reach them.
//! See [`docs/environment.md`](../../docs/environment.md#variable-precedence).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use crate::env::Environment;
use crate::error::Error;
use crate::location::MachineRoots;
use crate::manifest::check::ValueRule;
use crate::manifest::condition::{Bindings, EvalError, HostNamespaces};
use crate::manifest::item::ItemId;
use crate::manifest::template::{EnvAccess, TemplateError, TemplateString};
use crate::output::{Reporter, quoted_value};
use crate::vars::dynamic::{DynamicDeclaration, ResolvedDynamicVar};
use crate::vars::env_overrides;
use crate::vars::machine::MachineVars;
use crate::vars::name::VarName;

/// Verbosity level for variable-value reports (`-vv`).
const DETAIL: u8 = 2;

/// The most evaluations, of templates and dynamic declarations, that may be in progress inside
/// each other: a guard against overflowing the stack, not a rule about chain length.
pub(crate) const MAX_DEPTH: usize = 100;

/// How a report names a manifest's `[vars]`. An included manifest's also names
/// its inclusion.
const MANIFEST_LABEL: &str = "batfiles.toml";

/// Where a declaration came from. The order is the precedence order, lowest
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The `[vars]` of the manifest an `include-remote` opened, applying only to
    /// that inclusion's records. Labeled by the inclusion. At most one per scope.
    IncludedManifest(String),
    /// The leaf repository's `[vars]`.
    LeafManifest,
    /// An `include-remote`'s `vars` overrides, applying only to that
    /// inclusion's records. Labeled by the inclusion. At most one per scope.
    InclusionOverrides(String),
    /// The machine-local `vars.toml`.
    Machine,
    /// A `BATFILES_VAR_*` variable in this run's environment.
    Environment,
    /// A `--var` on this command line.
    CommandLine,
}

impl Origin {
    /// How a report names this origin.
    fn label(&self) -> Cow<'_, str> {
        match self {
            Self::IncludedManifest(label) => Cow::Owned(format!("{MANIFEST_LABEL} of {label}")),
            Self::LeafManifest => Cow::Borrowed(MANIFEST_LABEL),
            Self::InclusionOverrides(label) => Cow::Borrowed(label),
            Self::Machine => Cow::Borrowed("vars.toml"),
            Self::Environment => Cow::Borrowed("BATFILES_VAR_*"),
            Self::CommandLine => Cow::Borrowed("--var"),
        }
    }

    /// Return the inclusion's unformatted label, or `None` for a run-level origin.
    fn inclusion(&self) -> Option<&str> {
        match self {
            Self::IncludedManifest(label) | Self::InclusionOverrides(label) => Some(label),
            _ => None,
        }
    }
}

/// One declared value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarValue {
    /// A literal string: written in a state file, the environment, or on the
    /// command line, or a manifest value with no `${...}` in it.
    Static(String),
    /// A manifest's `[vars]` value, evaluated in the scope that first reads it, or an
    /// inclusion's `vars` override that a higher layer overrides, never evaluated.
    Template(TemplateString),
    /// An inclusion's `vars` override, already evaluated in the leaf's scope.
    Evaluated {
        template: TemplateString,
        result: Resolved,
    },
    /// A manifest's dynamic declaration, resolved in the scope that first reads it. One that
    /// produces no value still overrides the layers beneath it, and has no value.
    Dynamic(DynamicDeclaration),
}

impl VarValue {
    /// A manifest value as a layer holds it: literal text as is, anything else as a template.
    pub fn written(template: &TemplateString) -> Self {
        match template.literal() {
            Some(literal) => Self::Static(literal.to_owned()),
            None => Self::Template(template.clone()),
        }
    }

    /// The template a listing shows beside the value, if the value was computed from one.
    fn template(&self) -> Option<&TemplateString> {
        match self {
            Self::Template(template) | Self::Evaluated { template, .. } => Some(template),
            Self::Static(_) | Self::Dynamic(_) => None,
        }
    }
}

/// A declared variable's value, or why it has none.
pub(crate) type Resolved = Result<String, NoValue>;

/// Why a declared variable has no value. The reason names variables, never values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoValue {
    reason: String,
    /// Whether the reason is already in the listing, as a dynamic declaration's state.
    dynamic: bool,
}

impl NoValue {
    /// A dynamic declaration that produced no value.
    fn dynamic(resolved: &ResolvedDynamicVar) -> Self {
        Self {
            reason: resolved.describe(),
            dynamic: true,
        }
    }

    /// A template that could not be evaluated.
    fn template(error: &TemplateError) -> Self {
        let reason = match error {
            TemplateError::Evaluation { error, .. } => match error {
                EvalError::Undeclared { name } => format!("`{name}` is not declared"),
                EvalError::NoValue { name, reason } => format!("reads `{name}`: {reason}"),
                other => other.to_string(),
            },
            other => other.to_string(),
        };
        Self {
            reason,
            dynamic: false,
        }
    }

    /// A read its scope recorded as a [`FailedRead`], which makes the command fail.
    fn failed(read: &FailedRead) -> Self {
        let reason = match read {
            FailedRead::Cycle(_) => "its value refers back to itself",
            FailedRead::TooDeep(_) => "its evaluation nests too deeply",
        };
        Self {
            reason: reason.to_owned(),
            dynamic: false,
        }
    }
}

/// A read that fails the command, with the names in the order they were read.
#[derive(Debug, Clone)]
enum FailedRead {
    /// A read of a variable already being evaluated; the chain ends with the repeated name.
    Cycle(Vec<String>),
    /// A read that would nest more than [`MAX_DEPTH`] evaluations; the chain ends with the
    /// name that would exceed it.
    TooDeep(Vec<String>),
}

impl FailedRead {
    fn error(&self) -> Error {
        match self {
            Self::Cycle(chain) => Error::VariableCycle {
                chain: chain.join(" -> "),
            },
            Self::TooDeep(chain) => Error::VariableDepth {
                chain: chain.join(" -> "),
                limit: MAX_DEPTH,
            },
        }
    }
}

/// The reason alone, such as `command failed` or `` `nope` is not declared ``.
impl fmt::Display for NoValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

/// One source and everything it declared.
#[derive(Debug, Clone)]
struct Layer {
    origin: Origin,
    values: BTreeMap<VarName, VarValue>,
    /// The remote whose templates these are, when it may not read `env`.
    env_denied_by: Option<ItemId>,
}

impl Layer {
    fn new(origin: Origin, values: BTreeMap<VarName, VarValue>) -> Self {
        Self {
            origin,
            values,
            env_denied_by: None,
        }
    }

    /// Whether this layer's templates may read `env`.
    fn env(&self) -> EnvAccess<'_> {
        match &self.env_denied_by {
            Some(remote) => EnvAccess::DeniedBy(remote),
            None => EnvAccess::Allowed,
        }
    }
}

/// What one name's winning declaration evaluated to in a scope.
#[derive(Debug)]
struct Evaluation {
    resolved: Resolved,
    /// The variables the evaluation read itself, not those they read in turn.
    reads: BTreeSet<String>,
    /// What a dynamic declaration resolved to, for a listing to describe.
    dynamic: Option<ResolvedDynamicVar>,
}

/// One evaluation in progress, and the variables it has read so far.
#[derive(Debug)]
struct Frame {
    name: String,
    reads: BTreeSet<String>,
}

/// Variable layers for one condition scope, stored in increasing precedence
/// order, and the values read from them so far. A run has its own; inclusions
/// may derive their own scopes.
///
/// No borrow of the scope's own state is held across an evaluation, which can read variables.
#[derive(Debug)]
pub(crate) struct VarScope {
    layers: Vec<Layer>,
    /// Each name read so far, by its winning declaration's evaluation.
    evaluated: RefCell<BTreeMap<String, Evaluation>>,
    /// The evaluations in progress, outermost first.
    active: RefCell<Vec<Frame>>,
    /// The first read that fails the command.
    failed: RefCell<Option<FailedRead>>,
}

impl VarScope {
    /// Read the machine and environment layers and stack them with the leaf's `[vars]`
    /// (`manifest`, as [`layer`](crate::vars::dynamic::DynamicVarResolver::layer) built it) and
    /// every `--var` (`cli`, in written order), then [prime](Self::prime) the scope against
    /// `host`.
    ///
    /// An unreadable or malformed `vars.toml` or dynamic-variable cache fails;
    /// [`env_overrides`] warns about and drops unusable environment names. A cycle or
    /// excessive nesting does not fail here: the caller saves the resolver, then calls
    /// [`check_reads`](Self::check_reads).
    pub fn resolve(
        manifest: BTreeMap<VarName, VarValue>,
        roots: &MachineRoots,
        env: &Environment,
        cli: &[(VarName, String)],
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Result<Rc<Self>, Error> {
        let machine = MachineVars::load(&roots.machine_vars_path())?;
        let environment = env_overrides::overrides(env, reporter);
        let scope = Rc::new(Self::stack(manifest, machine.values, environment, cli));
        scope.prime(host)?;
        Ok(scope)
    }

    /// Stack four already-read layers in increasing precedence order.
    pub fn stack(
        manifest: BTreeMap<VarName, VarValue>,
        machine: BTreeMap<VarName, String>,
        environment: BTreeMap<VarName, String>,
        cli: &[(VarName, String)],
    ) -> Self {
        Self::of(vec![
            Layer::new(Origin::LeafManifest, manifest),
            Layer::new(Origin::Machine, statics(machine)),
            Layer::new(Origin::Environment, statics(environment)),
            Layer::new(Origin::CommandLine, statics(cli_overrides(cli))),
        ])
    }

    /// A scope over `layers`, with nothing evaluated yet.
    fn of(layers: Vec<Layer>) -> Self {
        Self {
            layers,
            evaluated: RefCell::default(),
            active: RefCell::default(),
            failed: RefCell::default(),
        }
    }

    /// Derive an inclusion scope with remote variables below the leaf layer and inclusion
    /// overrides directly above it, then [prime](Self::prime) it against `host`. `label`
    /// identifies both added layers. `remote_env` is the included remote when its templates may
    /// not read `env`.
    ///
    /// Each override in force is evaluated now, in this scope, reading `env` and the host
    /// namespaces in `host`; one that fails has no value. One a machine, environment, or
    /// command-line value overrides is kept unevaluated, for provenance. Fails as
    /// [`check_reads`](Self::check_reads) does for the variables an override reads, and on a
    /// dynamic-variable cache that cannot be read. A cycle or excessive nesting in the derived
    /// scope is left for its own [`check_reads`](Self::check_reads).
    ///
    /// Call on the run's base scope. Each scope contains at most one layer
    /// of each kind.
    pub fn with_inclusion(
        self: &Rc<Self>,
        remote: &BTreeMap<VarName, VarValue>,
        remote_env: Option<&ItemId>,
        overrides: &BTreeMap<VarName, TemplateString>,
        label: &str,
        host: &HostNamespaces,
    ) -> Result<Rc<Self>, Error> {
        let overrides = overrides
            .iter()
            .map(|(name, template)| {
                let value = match VarValue::written(template) {
                    VarValue::Template(template) if !self.overridden_above_leaf(name) => {
                        VarValue::Evaluated {
                            result: self.evaluate(&template, EnvAccess::Allowed, host),
                            template,
                        }
                    }
                    unevaluated => unevaluated,
                };
                (name.clone(), value)
            })
            .collect();
        self.check_reads()?;
        let mut layers = vec![Layer {
            origin: Origin::IncludedManifest(label.to_owned()),
            values: remote.clone(),
            env_denied_by: remote_env.cloned(),
        }];
        let mut overrides = Some(overrides);
        for layer in self.base_layers() {
            let leaf = matches!(layer.origin, Origin::LeafManifest);
            layers.push(layer.clone());
            // `stack` always writes a leaf layer, so the overrides are added
            // exactly once.
            if leaf && let Some(values) = overrides.take() {
                layers.push(Layer::new(
                    Origin::InclusionOverrides(label.to_owned()),
                    values,
                ));
            }
        }
        let scope = Rc::new(Self::of(layers));
        scope.prime(host)?;
        Ok(scope)
    }

    /// Look up every name this scope declares, against `host`, so that each winning template is
    /// evaluated and each winning dynamic declaration resolved now. Before any lookup, load the
    /// dynamic-variable cache if a dynamic declaration wins, and fail if it cannot be read. A
    /// cycle or excessive nesting is recorded for [`check_reads`](Self::check_reads), not
    /// returned.
    fn prime(self: &Rc<Self>, host: &HostNamespaces) -> Result<(), Error> {
        let names = self.names();
        let winning_dynamic = names
            .iter()
            .find_map(|name| match self.winner(name.as_str()) {
                Some(VarValue::Dynamic(declaration)) => Some(declaration),
                _ => None,
            });
        if let Some(declaration) = winning_dynamic {
            declaration.load_cache()?;
        }
        for name in names {
            self.lookup(name.as_str(), host);
        }
        Ok(())
    }

    /// Whether a layer above the leaf's `[vars]`, and so above any inclusion override,
    /// declares `name`.
    fn overridden_above_leaf(&self, name: &VarName) -> bool {
        self.declaring(name.as_str())
            .next()
            .is_some_and(|(origin, _)| {
                matches!(
                    origin,
                    Origin::Machine | Origin::Environment | Origin::CommandLine
                )
            })
    }

    /// The run's own layers, from which an inclusion scope is derived.
    ///
    /// Requires the run's base scope. Panics in debug builds if it contains
    /// inclusion layers; release builds omit those layers.
    fn base_layers(&self) -> impl Iterator<Item = &Layer> {
        debug_assert!(
            self.derived_layers().next().is_none(),
            "an inclusion scope is derived from the run's base scope, not from another scope"
        );
        self.layers
            .iter()
            .filter(|layer| layer.origin.inclusion().is_none())
    }

    /// The value of `name` in this scope, or `None` for an undeclared name. A
    /// declaration with no value still overrides lower layers.
    ///
    /// A template is evaluated, and a dynamic declaration resolved, the first time its name is
    /// read; the template against this scope and `host`, reading `env` as its declaring manifest
    /// may. The result is kept for later reads. Reading a name being evaluated, or one that would
    /// nest more than [`MAX_DEPTH`] evaluations, records a failed read, which
    /// [`check_reads`](Self::check_reads) then reports, and has no value.
    pub fn lookup(self: &Rc<Self>, name: &str, host: &HostNamespaces) -> Option<Resolved> {
        let resolved = match self.memoized(name) {
            Some(resolved) => resolved,
            None => {
                let (layer, value) = self.declaring_layers(name).next()?;
                let evaluation = match value {
                    VarValue::Static(value) => Evaluation::of(Ok(value.clone())),
                    VarValue::Evaluated { result, .. } => Evaluation::of(result.clone()),
                    VarValue::Template(template) => {
                        match self.nested(name, || self.evaluate(template, layer.env(), host)) {
                            Ok((resolved, reads)) => Evaluation {
                                resolved,
                                reads,
                                dynamic: None,
                            },
                            Err(no_value) => return Some(Err(no_value)),
                        }
                    }
                    VarValue::Dynamic(declaration) => {
                        match self.nested(name, || declaration.resolve()) {
                            Ok((resolved, reads)) => Evaluation {
                                resolved: resolved
                                    .value
                                    .clone()
                                    .ok_or_else(|| NoValue::dynamic(&resolved)),
                                reads,
                                dynamic: Some(resolved),
                            },
                            Err(no_value) => return Some(Err(no_value)),
                        }
                    }
                };
                let resolved = evaluation.resolved.clone();
                self.evaluated
                    .borrow_mut()
                    .insert(name.to_owned(), evaluation);
                resolved
            }
        };
        if let Some(frame) = self.active.borrow_mut().last_mut() {
            frame.reads.insert(name.to_owned());
        }
        Some(resolved)
    }

    /// The value already recorded for `name`, if any.
    fn memoized(&self, name: &str) -> Option<Resolved> {
        self.evaluated
            .borrow()
            .get(name)
            .map(|evaluation| evaluation.resolved.clone())
    }

    /// Run `evaluate`, the evaluation of `name`, one level deeper, and return its result with
    /// the variables it read itself. A read of a name already being evaluated, or one past
    /// [`MAX_DEPTH`], runs nothing, records the failed read, and has no value.
    fn nested<T>(
        &self,
        name: &str,
        evaluate: impl FnOnce() -> T,
    ) -> Result<(T, BTreeSet<String>), NoValue> {
        {
            let mut active = self.active.borrow_mut();
            let names: Vec<&str> = active.iter().map(|frame| frame.name.as_str()).collect();
            let failed = if let Some(start) = names.iter().position(|active| *active == name) {
                Some(FailedRead::Cycle(chain(&names[start..], name)))
            } else if names.len() >= MAX_DEPTH {
                Some(FailedRead::TooDeep(chain(&names, name)))
            } else {
                None
            };
            if let Some(failed) = failed {
                let no_value = NoValue::failed(&failed);
                self.failed.borrow_mut().get_or_insert(failed);
                return Err(no_value);
            }
            active.push(Frame {
                name: name.to_owned(),
                reads: BTreeSet::new(),
            });
        }
        let result = evaluate();
        let frame = self.active.borrow_mut().pop();
        Ok((result, frame.map(|frame| frame.reads).unwrap_or_default()))
    }

    /// Why `name`, already read in this scope, has no value; `None` if it has one, is
    /// undeclared, or has not been read.
    pub fn no_value(&self, name: &str) -> Option<NoValue> {
        self.evaluated.borrow().get(name)?.resolved.clone().err()
    }

    /// Run `read`, an evaluation of a template that is not itself a declaration, as though it
    /// were a `[vars]` value named `label`: the variables it reads nest one evaluation deeper,
    /// toward [`MAX_DEPTH`], and a failed read's chain starts with `label`. `label` must not be
    /// a variable name, so that no read is taken for a cycle through it. Returns `read`'s result
    /// with the variables it read itself.
    pub fn as_value<T>(&self, label: &str, read: impl FnOnce() -> T) -> (T, BTreeSet<String>) {
        self.active.borrow_mut().push(Frame {
            name: label.to_owned(),
            reads: BTreeSet::new(),
        });
        let result = read();
        let frame = self.active.borrow_mut().pop();
        (result, frame.map(|frame| frame.reads).unwrap_or_default())
    }

    /// Each variable among `reads`, or those they read in turn, whose dynamic declaration the
    /// never policy kept from being captured, with how a listing describes its state. Sorted by
    /// name.
    pub fn uncaptured_reads(&self, reads: &BTreeSet<String>) -> Vec<(String, String)> {
        let evaluated = self.evaluated.borrow();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut pending: Vec<&str> = reads.iter().map(String::as_str).collect();
        let mut uncaptured = BTreeMap::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            let Some(evaluation) = evaluated.get(name) else {
                continue;
            };
            pending.extend(evaluation.reads.iter().map(String::as_str));
            if let Some(resolved) = &evaluation.dynamic
                && resolved.state.uncaptured()
            {
                uncaptured.insert(name.to_owned(), resolved.describe());
            }
        }
        uncaptured.into_iter().collect()
    }

    /// Fail if any read in this scope found variables that refer to each other in a cycle
    /// ([`Error::VariableCycle`]) or nest more than [`MAX_DEPTH`] evaluations
    /// ([`Error::VariableDepth`]).
    pub fn check_reads(&self) -> Result<(), Error> {
        match &*self.failed.borrow() {
            Some(failed) => Err(failed.error()),
            None => Ok(()),
        }
    }

    /// `template`, evaluated against this scope and `host`, reading `env` as `env` permits.
    fn evaluate(
        self: &Rc<Self>,
        template: &TemplateString,
        env: EnvAccess<'_>,
        host: &HostNamespaces,
    ) -> Resolved {
        let bindings = Bindings::new(self, host);
        template
            .evaluate(ValueRule::Text, &bindings, env)
            .map(Cow::into_owned)
            .map_err(|error| NoValue::template(&error))
    }

    /// The declaration of `name` in force, if any.
    fn winner(&self, name: &str) -> Option<&VarValue> {
        self.declaring(name).next().map(|(_, value)| value)
    }

    /// Declarations of arbitrary `name` text, highest precedence first.
    /// Returns an empty iterator if no layer declares it.
    fn declaring<'a>(&'a self, name: &str) -> impl Iterator<Item = (&'a Origin, &'a VarValue)> {
        self.declaring_layers(name)
            .map(|(layer, value)| (&layer.origin, value))
    }

    /// [`Self::declaring`], with each declaration's whole layer.
    fn declaring_layers<'a>(
        &'a self,
        name: &str,
    ) -> impl Iterator<Item = (&'a Layer, &'a VarValue)> {
        self.layers
            .iter()
            .rev()
            .filter_map(move |layer| Some((layer, layer.values.get(name)?)))
    }

    /// Every name any layer declared, in order and without repeats.
    fn names(&self) -> BTreeSet<&VarName> {
        self.layers
            .iter()
            .flat_map(|layer| layer.values.keys())
            .collect()
    }

    /// Report effective values and origins at `-vv`, indented under a heading, evaluating
    /// templates against `host`. An empty scope produces no output. Values are quoted for
    /// single-line output. A cycle among the variables shown fails.
    pub fn report(
        self: &Rc<Self>,
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Result<(), Error> {
        self.report_lines("variables:", self.names(), host, reporter)
    }

    /// Report at `-vv`, under the inclusion's label, every name its two layers
    /// declare, each with the layer in force; an overridden declaration shows
    /// as shadowed. Silent for the run's base scope. Fails as [`Self::report`] does.
    pub fn report_inclusion(
        self: &Rc<Self>,
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Result<(), Error> {
        let Some((heading, names)) = self.inclusion_block() else {
            return Ok(());
        };
        self.report_lines(&heading, names, host, reporter)
    }

    /// The heading and names of the inclusion block, or `None` for the run's
    /// base scope.
    fn inclusion_block(&self) -> Option<(String, BTreeSet<&VarName>)> {
        let mut inclusion = None;
        let mut names = BTreeSet::new();
        for layer in self.derived_layers() {
            // Both inclusion layers use the same label.
            inclusion = layer.origin.inclusion();
            names.extend(layer.values.keys());
        }
        Some((format!("{} variables:", inclusion?), names))
    }

    /// The layers [derived](Self::with_inclusion) for one inclusion: the
    /// included remote's `[vars]` and the inclusion's own overrides, lowest
    /// first. Empty for the run's base scope.
    fn derived_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers
            .iter()
            .filter(|layer| layer.origin.inclusion().is_some())
    }

    /// One `-vv` block: the heading, then each name's line indented. Silent
    /// when there are no lines or `-vv` is not shown.
    fn report_lines(
        self: &Rc<Self>,
        heading: &str,
        names: BTreeSet<&VarName>,
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Result<(), Error> {
        if !reporter.shows_detail(DETAIL) {
            return Ok(());
        }
        let lines = self.lines_for(names, host)?;
        if lines.is_empty() {
            return Ok(());
        }
        reporter.detail(DETAIL, heading);
        for line in lines {
            reporter.detail(DETAIL, &format!("  {line}"));
        }
        Ok(())
    }

    /// Print effective values and origins to standard output, evaluating templates against
    /// `host`. An empty scope produces only a status message on standard error. A cycle among
    /// the variables fails before anything is printed.
    pub fn list(self: &Rc<Self>, host: &HostNamespaces, reporter: &Reporter) -> Result<(), Error> {
        let lines = self.lines_for(self.names(), host)?;
        if lines.is_empty() {
            reporter.info("no variables are set");
            return Ok(());
        }
        for line in lines {
            reporter.data(&line);
        }
        Ok(())
    }

    /// One line per name in `names`, aligned to the widest of them. Fails on a cycle.
    fn lines_for(
        self: &Rc<Self>,
        names: BTreeSet<&VarName>,
        host: &HostNamespaces,
    ) -> Result<Vec<String>, Error> {
        let width = names
            .iter()
            .map(|name| name.as_str().len())
            .max()
            .unwrap_or_default();
        let lines = names
            .into_iter()
            .filter_map(|name| self.line(name, width, host))
            .collect();
        self.check_reads()?;
        Ok(lines)
    }

    /// Format a variable's effective value, origin, template, dynamic state or reason for
    /// having no value, and shadowed origins. Quote values and templates for single-line
    /// output. Return `None` if no layer declares the name.
    fn line(
        self: &Rc<Self>,
        name: &VarName,
        width: usize,
        host: &HostNamespaces,
    ) -> Option<String> {
        let name = name.as_str();
        let resolved = self.lookup(name, host)?;
        let dynamic = self
            .evaluated
            .borrow()
            .get(name)
            .and_then(|evaluation| evaluation.dynamic.clone());
        let mut declaring = self.declaring(name);
        let (origin, winner) = declaring.next()?;
        let value = match &resolved {
            Ok(value) => quoted_value(value),
            Err(_) => "no value".to_owned(),
        };
        let mut label = vec![origin.label().into_owned()];
        if let Some(template) = winner.template() {
            label.push(format!("template {}", quoted_value(template.source())));
        }
        label.extend(dynamic.map(|resolved| resolved.describe()));
        if let Err(no_value) = &resolved
            && !no_value.dynamic
        {
            label.push(no_value.to_string());
        }
        let shadowed: Vec<Cow<'_, str>> = declaring.map(|(origin, _)| origin.label()).collect();
        let over = if shadowed.is_empty() {
            String::new()
        } else {
            format!("; over {}", shadowed.join(", "))
        };
        Some(format!(
            "{name:<width$} = {value} ({}{over})",
            label.join(", ")
        ))
    }
}

/// `names` read in order, then `next`.
fn chain(names: &[&str], next: &str) -> Vec<String> {
    names
        .iter()
        .copied()
        .chain([next])
        .map(str::to_owned)
        .collect()
}

impl Evaluation {
    /// A value that read no variable.
    fn of(resolved: Resolved) -> Self {
        Self {
            resolved,
            reads: BTreeSet::new(),
            dynamic: None,
        }
    }
}

/// A layer of plain strings.
pub(crate) fn statics(values: BTreeMap<VarName, String>) -> BTreeMap<VarName, VarValue> {
    values
        .into_iter()
        .map(|(name, value)| (name, VarValue::Static(value)))
        .collect()
}

/// Collect `--var` pairs in argument order; the last value for each name wins.
fn cli_overrides(cli: &[(VarName, String)]) -> BTreeMap<VarName, String> {
    let mut values = BTreeMap::new();
    for (name, value) in cli {
        values.insert(name.clone(), value.clone());
    }
    values
}

#[cfg(test)]
mod tests;
