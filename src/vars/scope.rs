//! Resolve variable values and origins from manifest, machine, environment,
//! and CLI layers. Preserve shadowed declarations for provenance. A manifest's
//! values are templates, dynamic declarations, or cases; a scope resolves every winning
//! declaration when it is built, each once, after the variables its text names.
//! An inclusion's scope resolves only its own declarations and takes every other
//! winner's result from the run's scope.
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
use crate::manifest::data::DataTable;
use crate::manifest::file::ManifestFormat;
use crate::manifest::item::ItemId;
use crate::manifest::template::{EnvAccess, TemplateError, TemplateString};
use crate::output::{Reporter, quoted_value};
use crate::vars::cases::{CaseDeclaration, Chosen};
use crate::vars::data::{MachineData, ScopeData};
use crate::vars::dynamic::{
    DynamicDeclaration, DynamicValueState, MissingValueReason, ResolvedDynamicVar,
};
use crate::vars::env_overrides;
use crate::vars::machine::MachineVars;
use crate::vars::name::VarName;

/// Verbosity level for variable-value reports (`-vv`).
const DETAIL: u8 = 2;

/// Where a declaration came from. The order is the precedence order, lowest
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The `[vars]` of the manifest an `include-remote` opened, applying only to
    /// that inclusion's records. Labeled by its file and the inclusion. At most one per scope.
    IncludedManifest {
        format: ManifestFormat,
        inclusion: String,
    },
    /// The leaf repository's `[vars]`. Labeled by its file.
    LeafManifest(ManifestFormat),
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
            Self::IncludedManifest { format, inclusion } => {
                Cow::Owned(format!("{} of {inclusion}", format.file_name()))
            }
            Self::LeafManifest(format) => Cow::Borrowed(format.file_name()),
            Self::InclusionOverrides(label) => Cow::Borrowed(label),
            Self::Machine => Cow::Borrowed("vars.toml"),
            Self::Environment => Cow::Borrowed("BATFILES_VAR_*"),
            Self::CommandLine => Cow::Borrowed("--var"),
        }
    }

    /// Return the inclusion's unformatted label, or `None` for a run-level origin.
    fn inclusion(&self) -> Option<&str> {
        match self {
            Self::IncludedManifest {
                inclusion: label, ..
            }
            | Self::InclusionOverrides(label) => Some(label),
            _ => None,
        }
    }
}

/// The `[vars]` of one manifest, as
/// [`layer`](crate::vars::dynamic::DynamicVarResolver::layer) built them.
#[derive(Debug, Clone)]
pub(crate) struct ManifestVars {
    pub format: ManifestFormat,
    pub values: BTreeMap<VarName, VarValue>,
}

impl ManifestVars {
    /// `values` as a TOML leaf manifest's, to build a scope with.
    #[cfg(test)]
    pub fn leaf(values: BTreeMap<VarName, VarValue>) -> Option<Self> {
        Some(Self {
            format: ManifestFormat::Toml,
            values,
        })
    }
}

/// One declared value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarValue {
    /// A literal string: written in a state file, the environment, or on the
    /// command line, or a manifest value with no `${...}` in it.
    Static(String),
    /// A manifest's `[vars]` value, evaluated once where it was declared: the leaf's in the
    /// run's scope, a remote's in its inclusion's. Or an inclusion's `vars` override that a
    /// higher layer overrides, never evaluated.
    Template(TemplateString),
    /// An inclusion's `vars` override, already evaluated in the leaf's scope.
    Evaluated {
        template: TemplateString,
        result: Resolved,
    },
    /// A manifest's dynamic declaration, resolved where it was declared, as a template is. One
    /// that produces no value still overrides the layers beneath it, and has no value.
    Dynamic(DynamicDeclaration),
    /// A manifest's cases, chosen among where they were declared, as a template is evaluated.
    /// One that chooses no case, or whose chosen case has no value, still overrides the layers
    /// beneath it, and has no value.
    Cases(CaseDeclaration),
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
            Self::Static(_) | Self::Dynamic(_) | Self::Cases(_) => None,
        }
    }
}

/// A declared variable's value, or why it has none.
pub(crate) type Resolved = Result<String, NoValue>;

/// Why a declared variable has no value. The reason names variables, never values. Cloning it
/// is cheap, and a template that has no value because it read a variable with none shares that
/// variable's reason rather than copying it, so a chain of them takes memory in proportion to
/// its length. The whole chain is written out only when the reason is displayed.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NoValue {
    cause: Rc<Cause>,
    /// Whether the reason is already in the listing, as a dynamic declaration's state.
    dynamic: bool,
}

/// One link of a [`NoValue`] reason: `` reads `y` `` followed by `y`'s own reason, or, at the
/// end of the chain, the reason itself.
struct Cause {
    text: String,
    next: Option<Rc<Cause>>,
}

impl NoValue {
    /// A dynamic declaration that produced no value. One whose field failed shares that
    /// field's reason.
    pub(crate) fn dynamic(resolved: &ResolvedDynamicVar) -> Self {
        match &resolved.state {
            DynamicValueState::Missing(MissingValueReason::FieldFailed(reason)) => Self {
                cause: Rc::clone(&reason.cause),
                dynamic: true,
            },
            _ => Self::reason(resolved.describe(), true),
        }
    }

    /// A dynamic declaration's `field` that failed with `error`, having read `reads` directly.
    /// A field that read a variable with no value shares that variable's reason; any other
    /// failure is the error followed by the names the field read.
    pub fn field(field: &str, error: &TemplateError, reads: &BTreeSet<String>) -> Self {
        if let TemplateError::Evaluation {
            error: EvalError::NoValue { name, reason },
            ..
        } = error
        {
            return Self {
                cause: Rc::new(Cause {
                    text: format!("{field} reads `{name}`"),
                    next: Some(Rc::clone(&reason.cause)),
                }),
                dynamic: true,
            };
        }
        let mut text = format!("{field} {error}");
        if !reads.is_empty() {
            let names: Vec<String> = reads.iter().map(|name| format!("`{name}`")).collect();
            text.push_str(&format!(" (reads {})", names.join(", ")));
        }
        Self::reason(text, true)
    }

    /// A template that could not be evaluated.
    fn template(error: &TemplateError) -> Self {
        let text = match error {
            TemplateError::Evaluation { error, .. } => match error {
                EvalError::Undeclared { name, .. } => format!("`{name}` is not declared"),
                EvalError::NoValue { name, reason } => {
                    return Self {
                        cause: Rc::new(Cause {
                            text: format!("reads `{name}`"),
                            next: Some(Rc::clone(&reason.cause)),
                        }),
                        dynamic: false,
                    };
                }
                other => other.to_string(),
            },
            other => other.to_string(),
        };
        Self::reason(text, false)
    }

    /// Case `number`, chosen, whose payload has no value for `reason`.
    pub(crate) fn case(number: usize, reason: &Self) -> Self {
        Self {
            cause: Rc::new(Cause {
                text: format!("case {number}"),
                next: Some(Rc::clone(&reason.cause)),
            }),
            dynamic: reason.dynamic,
        }
    }

    /// Case `number`'s guard, which failed with `error` and so stopped selection. A guard that
    /// read a variable with no value shares that variable's reason.
    pub(crate) fn guard(number: usize, error: &EvalError) -> Self {
        let field = format!("case {number} when");
        let text = match error {
            EvalError::NoValue { name, reason } => {
                return Self {
                    cause: Rc::new(Cause {
                        text: format!("{field} reads `{name}`"),
                        next: Some(Rc::clone(&reason.cause)),
                    }),
                    dynamic: false,
                };
            }
            EvalError::Undeclared { name, .. } => {
                format!("{field} cannot be evaluated: `{name}` is not declared")
            }
            other => format!("{field} cannot be evaluated: {other}"),
        };
        Self::reason(text, false)
    }

    /// Cases none of whose guards held.
    pub(crate) fn unmatched() -> Self {
        Self::reason("no case matched".to_owned(), false)
    }

    /// A chosen command case that `remote` may not run. The leaf's manifest, in the format `leaf`,
    /// is where it could be allowed to.
    pub(crate) fn refused(remote: &ItemId, leaf: ManifestFormat) -> Self {
        Self::reason(
            format!(
                "command not run: remote `{remote}` is not allowed to run dynamic-variable \
                 commands; set `{}` on it to run them",
                leaf.enabled("allow-dynamic-vars")
            ),
            false,
        )
    }

    /// A reason that is not the reason of another variable.
    fn reason(text: String, dynamic: bool) -> Self {
        Self {
            cause: Rc::new(Cause { text, next: None }),
            dynamic,
        }
    }

    /// Each link of the reason, in order.
    fn links(&self) -> impl Iterator<Item = &Cause> {
        std::iter::successors(Some(&*self.cause), |cause| cause.next.as_deref())
    }
}

/// The reason alone, such as `command failed`, `` `nope` is not declared ``, or
/// `` reads `y`: `nope` is not declared ``.
impl fmt::Display for NoValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, cause) in self.links().enumerate() {
            if index > 0 {
                f.write_str(": ")?;
            }
            f.write_str(&cause.text)?;
        }
        Ok(())
    }
}

impl fmt::Debug for NoValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("NoValue").field(&self.to_string()).finish()
    }
}

/// Compared link by link, without recursion.
impl PartialEq for Cause {
    fn eq(&self, other: &Self) -> bool {
        let mut ours = std::iter::successors(Some(self), |cause| cause.next.as_deref());
        let mut theirs = std::iter::successors(Some(other), |cause| cause.next.as_deref());
        loop {
            match (ours.next(), theirs.next()) {
                (Some(ours), Some(theirs)) if ours.text == theirs.text => {}
                (None, None) => return true,
                _ => return false,
            }
        }
    }
}

impl Eq for Cause {}

/// Free a chain no other reason shares without recursion, however long it is.
impl Drop for Cause {
    fn drop(&mut self) {
        let mut next = self.next.take();
        while let Some(cause) = next {
            next = match Rc::try_unwrap(cause) {
                Ok(mut cause) => cause.next.take(),
                Err(_) => None,
            };
        }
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
    /// The case a case declaration chose, for a listing to describe.
    case: Option<Chosen>,
}

/// Variable layers for one condition scope, stored in increasing precedence
/// order, and every declared name's value. A run has its own; inclusions
/// may derive their own scopes.
///
/// A scope is [primed](Self::prime) before it is returned, so reading a variable only reads
/// what priming recorded. An inclusion's scope records only the names its own layers win; the
/// run's scope answers for every other name.
#[derive(Debug)]
pub(crate) struct VarScope {
    layers: Vec<Layer>,
    /// Each name whose winning declaration this scope evaluates, evaluated. Borrowed only
    /// between evaluations.
    evaluated: RefCell<BTreeMap<String, Evaluation>>,
    /// The run's scope, for a scope [derived](Self::with_inclusion) from it.
    base: Option<Rc<Self>>,
    /// What this scope's expressions read as `data`. An inclusion's scope has its own, and
    /// takes nothing from the run's by default.
    data: ScopeData,
}

impl VarScope {
    /// Read the machine and environment layers and stack them with the leaf's `[vars]`
    /// (`manifest`) and every `--var` (`cli`, in written order), as [`layered`](Self::layered)
    /// does. The leaf's `[data]` is `data`, overridden by the machine's.
    ///
    /// An unreadable or malformed `vars.toml` or `data.toml` fails, and so does whatever fails
    /// [`layered`](Self::layered); [`env_overrides`] warns about and drops unusable environment
    /// names.
    pub fn resolve(
        manifest: ManifestVars,
        data: &DataTable,
        roots: &MachineRoots,
        env: &Environment,
        cli: &[(VarName, String)],
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Result<Rc<Self>, Error> {
        let machine = MachineVars::load(&roots.machine_vars_path())?;
        let data = ScopeData::leaf(data, &MachineData::load(&roots.machine_data_path())?);
        let environment = env_overrides::overrides(env, reporter);
        Self::layered(Some(manifest), machine.values, environment, cli, data, host)
    }

    /// Stack four already-read layers in increasing precedence order, whose expressions read
    /// `data`, then [prime](Self::prime) the scope against `host`. Fails as priming does. Without
    /// a `manifest`, no message suggests declaring anything in one.
    pub fn layered(
        manifest: Option<ManifestVars>,
        machine: BTreeMap<VarName, String>,
        environment: BTreeMap<VarName, String>,
        cli: &[(VarName, String)],
        data: ScopeData,
        host: &HostNamespaces,
    ) -> Result<Rc<Self>, Error> {
        let scope = Rc::new(Self {
            data,
            ..Self::stack(manifest, machine, environment, cli)
        });
        scope.prime(host)?;
        Ok(scope)
    }

    /// A scope that declares nothing.
    #[cfg(test)]
    pub fn empty() -> Rc<Self> {
        Rc::new(Self::stack(None, BTreeMap::new(), BTreeMap::new(), &[]))
    }

    /// Stack four already-read layers in increasing precedence order, unprimed.
    fn stack(
        manifest: Option<ManifestVars>,
        machine: BTreeMap<VarName, String>,
        environment: BTreeMap<VarName, String>,
        cli: &[(VarName, String)],
    ) -> Self {
        let manifest = manifest.map(|ManifestVars { format, values }| {
            Layer::new(Origin::LeafManifest(format), values)
        });
        let above = [
            Layer::new(Origin::Machine, statics(machine)),
            Layer::new(Origin::Environment, statics(environment)),
            Layer::new(Origin::CommandLine, statics(cli_overrides(cli))),
        ];
        Self::of(manifest.into_iter().chain(above).collect())
    }

    /// A scope over `layers`, with nothing evaluated yet.
    fn of(layers: Vec<Layer>) -> Self {
        Self {
            layers,
            evaluated: RefCell::default(),
            base: None,
            data: ScopeData::default(),
        }
    }

    /// Derive an inclusion scope with remote variables below the leaf layer and inclusion
    /// overrides directly above it, then [prime](Self::prime) it against `host`. `label`
    /// identifies both added layers. `remote_env` is the included remote when its templates may
    /// not read `env`. The derived scope reads `data` alone, never this scope's.
    ///
    /// Each override in force is evaluated now, in this scope, reading `env` and the host
    /// namespaces in `host`; one that fails has no value. One a machine, environment, or
    /// command-line value overrides is kept unevaluated, for provenance.
    ///
    /// A name a run-level layer wins keeps this scope's value or reason for having none, read
    /// from this scope: a leaf template is not evaluated again, even if it reads a name the
    /// inclusion declares. Priming the derived scope evaluates only the remote's winning
    /// declarations, and fails as priming does.
    ///
    /// Call on the run's base scope, which has the leaf's manifest. Each scope contains at most
    /// one layer of each kind.
    pub fn with_inclusion(
        self: &Rc<Self>,
        remote: ManifestVars,
        remote_env: Option<&ItemId>,
        overrides: &BTreeMap<VarName, TemplateString>,
        data: ScopeData,
        label: &str,
        host: &HostNamespaces,
    ) -> Result<Rc<Self>, Error> {
        let overrides = overrides
            .iter()
            .map(|(name, template)| {
                let value = match VarValue::written(template) {
                    VarValue::Template(template) if !self.overridden_above_leaf(name) => {
                        let (result, _) = self.evaluate(&template, EnvAccess::Allowed, host);
                        VarValue::Evaluated { result, template }
                    }
                    unevaluated => unevaluated,
                };
                (name.clone(), value)
            })
            .collect();
        let mut layers = vec![Layer {
            origin: Origin::IncludedManifest {
                format: remote.format,
                inclusion: label.to_owned(),
            },
            values: remote.values,
            env_denied_by: remote_env.cloned(),
        }];
        let mut overrides = Some(overrides);
        for layer in self.base_layers() {
            let leaf = matches!(layer.origin, Origin::LeafManifest(_));
            layers.push(layer.clone());
            // A run's base scope has one leaf layer, so the overrides are added exactly once.
            if leaf && let Some(values) = overrides.take() {
                layers.push(Layer::new(
                    Origin::InclusionOverrides(label.to_owned()),
                    values,
                ));
            }
        }
        let scope = Rc::new(Self {
            base: Some(Rc::clone(self)),
            data,
            ..Self::of(layers)
        });
        scope.prime(host)?;
        Ok(scope)
    }

    /// Evaluate every name whose winning declaration this scope owns, against `host`, each after
    /// the declared names that declaration reads: each winning template is evaluated and each
    /// winning dynamic declaration resolved now. Before anything is evaluated, fail with
    /// [`Error::VariableCycle`] if winning declarations read each other in a cycle, then load
    /// the dynamic-variable cache if a dynamic declaration this scope owns wins, and fail if it
    /// cannot be read.
    fn prime(self: &Rc<Self>, host: &HostNamespaces) -> Result<(), Error> {
        let mut order = self.evaluation_order()?;
        order.retain(|name| !self.inherits(name));
        let winning_dynamic = order.iter().find_map(|name| match self.winner(name) {
            Some(VarValue::Dynamic(declaration)) => Some(declaration),
            Some(VarValue::Cases(cases)) => cases.may_capture(),
            _ => None,
        });
        if let Some(declaration) = winning_dynamic {
            declaration.load_cache()?;
        }
        for name in order {
            let Some((layer, value)) = self.declaring_layers(name).next() else {
                continue;
            };
            let evaluation = self.evaluate_declaration(layer, value, host);
            self.evaluated
                .borrow_mut()
                .insert(name.to_owned(), evaluation);
        }
        Ok(())
    }

    /// Every declared name, each after the declared names its winning declaration reads: the
    /// post-order of a depth-first search over the names in order, visiting each name's
    /// dependencies in order. Fails with [`Error::VariableCycle`], naming the search's path, if
    /// the declarations read each other in a cycle.
    fn evaluation_order(&self) -> Result<Vec<&str>, Error> {
        let names = self.names();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        let mut order = Vec::with_capacity(names.len());
        for root in names {
            let root = root.as_str();
            if done.contains(root) {
                continue;
            }
            // The search's path from `root`: each name with the dependencies it has yet to visit.
            let mut path = vec![(root, self.dependencies(root).into_iter())];
            let mut on_path = BTreeSet::from([root]);
            while let Some((name, pending)) = path.last_mut() {
                let name = *name;
                match pending.next() {
                    Some(dependency) if done.contains(dependency) => {}
                    Some(dependency) if on_path.contains(dependency) => {
                        let start = path
                            .iter()
                            .position(|(on_path, _)| *on_path == dependency)
                            .unwrap_or_default();
                        let chain: Vec<&str> = path[start..]
                            .iter()
                            .map(|(name, _)| *name)
                            .chain([dependency])
                            .collect();
                        return Err(Error::VariableCycle {
                            chain: chain.join(" -> "),
                            inclusion: self.inclusion().map(str::to_owned),
                        });
                    }
                    Some(dependency) => {
                        on_path.insert(dependency);
                        path.push((dependency, self.dependencies(dependency).into_iter()));
                    }
                    None => {
                        path.pop();
                        on_path.remove(name);
                        done.insert(name);
                        order.push(name);
                    }
                }
            }
        }
        Ok(order)
    }

    /// The declared names `name`'s winning declaration reads, in order. Only a template or a
    /// dynamic declaration this scope evaluates reads any; an [inherited](Self::inherits) value
    /// is already settled.
    fn dependencies(&self, name: &str) -> BTreeSet<&str> {
        if self.inherits(name) {
            return BTreeSet::new();
        }
        let variables = match self.winner(name) {
            Some(VarValue::Template(template)) => template.variables(),
            Some(VarValue::Dynamic(declaration)) => declaration.variables(),
            Some(VarValue::Cases(cases)) => cases.variables(),
            _ => return BTreeSet::new(),
        };
        variables
            .into_iter()
            .filter(|variable| self.winner(variable).is_some())
            .collect()
    }

    /// The label of the inclusion this scope was [derived](Self::with_inclusion) for, or `None`
    /// for the run's base scope.
    fn inclusion(&self) -> Option<&str> {
        self.derived_layers()
            .find_map(|layer| layer.origin.inclusion())
    }

    /// `value`, declared in `layer`, evaluated against this scope and `host`: a template, or a
    /// dynamic declaration's fields, reading `env` as `layer` may.
    fn evaluate_declaration(
        self: &Rc<Self>,
        layer: &Layer,
        value: &VarValue,
        host: &HostNamespaces,
    ) -> Evaluation {
        match value {
            VarValue::Static(value) => Evaluation::of(Ok(value.clone())),
            VarValue::Evaluated { result, .. } => Evaluation::of(result.clone()),
            VarValue::Template(template) => {
                let (resolved, reads) = self.evaluate(template, layer.env(), host);
                Evaluation {
                    resolved,
                    reads,
                    dynamic: None,
                    case: None,
                }
            }
            VarValue::Dynamic(declaration) => {
                let (resolved, reads) = declaration.resolve(self, host, layer.env());
                Evaluation {
                    resolved: resolved
                        .value
                        .clone()
                        .ok_or_else(|| NoValue::dynamic(&resolved)),
                    reads,
                    dynamic: Some(resolved),
                    case: None,
                }
            }
            VarValue::Cases(cases) => {
                let selection = cases.select(self, host, layer.env());
                Evaluation {
                    resolved: selection.resolved,
                    reads: selection.reads,
                    dynamic: selection.dynamic,
                    case: selection.chosen,
                }
            }
        }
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

    /// Whether `name`'s winning declaration is a run-level layer's in a scope
    /// [derived](Self::with_inclusion) for an inclusion, so that the run's scope evaluated it.
    fn inherits(&self, name: &str) -> bool {
        self.base.is_some()
            && self
                .declaring(name)
                .next()
                .is_some_and(|(origin, _)| origin.inclusion().is_none())
    }

    /// The scope that evaluated `name`'s winning declaration: the run's scope for an
    /// [inherited](Self::inherits) name, otherwise this one.
    fn owner(&self, name: &str) -> &Self {
        match &self.base {
            Some(base) if self.inherits(name) => base,
            _ => self,
        }
    }

    /// The evaluation of `name` passed to `read`, or `None` for an undeclared name.
    fn evaluation<R>(&self, name: &str, read: impl FnOnce(&Evaluation) -> R) -> Option<R> {
        let owner = self.owner(name);
        let value = owner.evaluated.borrow().get(name).map(read);
        debug_assert!(
            value.is_some() || owner.winner(name).is_none(),
            "`{name}` is declared but was read before it was evaluated"
        );
        value
    }

    /// The format of the leaf's manifest, in an inclusion's scope too, or `None` if the scope was
    /// built without it.
    pub fn leaf_manifest(&self) -> Option<ManifestFormat> {
        self.layers.iter().find_map(|layer| match layer.origin {
            Origin::LeafManifest(format) => Some(format),
            _ => None,
        })
    }

    /// The structured data this scope's expressions read.
    pub fn data(&self) -> &ScopeData {
        &self.data
    }

    /// The value of `name` in this scope, or `None` for an undeclared name. A
    /// declaration with no value still overrides lower layers.
    pub fn lookup(&self, name: &str) -> Option<Resolved> {
        self.evaluation(name, |evaluation| evaluation.resolved.clone())
    }

    /// Why `name` has no value in this scope; `None` if it has one or is undeclared.
    pub fn no_value(&self, name: &str) -> Option<NoValue> {
        self.lookup(name)?.err()
    }

    /// Each variable among `reads`, or those they read in turn, whose dynamic declaration the
    /// never policy kept from being captured, with how a listing describes its state. Sorted by
    /// name. A name an evaluation read is followed in the scope that evaluated it, so a leaf
    /// template's reads are the leaf's even in an inclusion's scope.
    pub fn uncaptured_reads(&self, reads: &BTreeSet<String>) -> Vec<(String, String)> {
        let mut seen: BTreeSet<(*const Self, String)> = BTreeSet::new();
        let mut pending: Vec<(&Self, String)> =
            reads.iter().map(|name| (self, name.clone())).collect();
        let mut uncaptured = BTreeMap::new();
        while let Some((scope, name)) = pending.pop() {
            let owner = scope.owner(&name);
            if !seen.insert((std::ptr::from_ref(owner), name.clone())) {
                continue;
            }
            let evaluated = owner.evaluated.borrow();
            let Some(evaluation) = evaluated.get(&name) else {
                continue;
            };
            pending.extend(evaluation.reads.iter().map(|read| (owner, read.clone())));
            if let Some(resolved) = &evaluation.dynamic
                && resolved.state.uncaptured()
            {
                uncaptured.insert(name, resolved.describe());
            }
        }
        uncaptured.into_iter().collect()
    }

    /// `template`, evaluated against this scope and `host`, reading `env` as `env` permits, with
    /// the variables it read.
    pub(crate) fn evaluate(
        self: &Rc<Self>,
        template: &TemplateString,
        env: EnvAccess<'_>,
        host: &HostNamespaces,
    ) -> (Resolved, BTreeSet<String>) {
        let bindings = Bindings::new(self, host);
        let resolved = template
            .evaluate(ValueRule::Text, &bindings, env)
            .map(Cow::into_owned)
            .map_err(|error| NoValue::template(&error));
        (resolved, bindings.reads())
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

    /// Report effective values and origins at `-vv`, indented under a heading. An empty scope
    /// produces no output. Values are quoted for single-line output.
    pub fn report(&self, reporter: &Reporter) {
        self.report_lines("variables:", self.names(), reporter);
    }

    /// Report at `-vv`, under the inclusion's label, every name its two layers
    /// declare, each with the layer in force; an overridden declaration shows
    /// as shadowed. Silent for the run's base scope.
    pub fn report_inclusion(&self, reporter: &Reporter) {
        if let Some((heading, names)) = self.inclusion_block() {
            self.report_lines(&heading, names, reporter);
        }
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
    fn report_lines(&self, heading: &str, names: BTreeSet<&VarName>, reporter: &Reporter) {
        if !reporter.shows_detail(DETAIL) {
            return;
        }
        let lines = self.lines_for(names);
        if lines.is_empty() {
            return;
        }
        reporter.detail(DETAIL, heading);
        for line in lines {
            reporter.detail(DETAIL, &format!("  {line}"));
        }
    }

    /// Print effective values and origins to standard output. An empty scope produces only a
    /// status message on standard error.
    pub fn list(&self, reporter: &Reporter) {
        let lines = self.lines_for(self.names());
        if lines.is_empty() {
            reporter.info("no variables are set");
            return;
        }
        for line in lines {
            reporter.data(&line);
        }
    }

    /// One line per name in `names`, aligned to the widest of them.
    fn lines_for(&self, names: BTreeSet<&VarName>) -> Vec<String> {
        let width = names
            .iter()
            .map(|name| name.as_str().len())
            .max()
            .unwrap_or_default();
        names
            .into_iter()
            .filter_map(|name| self.line(name, width))
            .collect()
    }

    /// Format a variable's effective value, origin, template, dynamic state or reason for
    /// having no value, and shadowed origins. Quote values and templates for single-line
    /// output. Return `None` if no layer declares the name.
    fn line(&self, name: &VarName, width: usize) -> Option<String> {
        let name = name.as_str();
        let (resolved, dynamic, case) = self.evaluation(name, |evaluation| {
            (
                evaluation.resolved.clone(),
                evaluation.dynamic.clone(),
                evaluation.case.clone(),
            )
        })?;
        let mut declaring = self.declaring(name);
        let (origin, winner) = declaring.next()?;
        let value = match &resolved {
            Ok(value) => quoted_value(value),
            Err(_) => "no value".to_owned(),
        };
        let mut label = vec![origin.label().into_owned()];
        let template = match &case {
            Some(chosen) => {
                label.push(format!("case {}", chosen.number));
                chosen.template.as_ref()
            }
            None => winner.template(),
        };
        if let Some(template) = template {
            label.push(format!("template {}", quoted_value(template.source())));
        }
        label.extend(dynamic.map(|resolved| resolved.describe()));
        let reason = match &case {
            Some(chosen) => chosen.reason.as_ref(),
            None => resolved.as_ref().err().filter(|no_value| !no_value.dynamic),
        };
        label.extend(reason.map(NoValue::to_string));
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

impl Evaluation {
    /// A value that read no variable.
    fn of(resolved: Resolved) -> Self {
        Self {
            resolved,
            reads: BTreeSet::new(),
            dynamic: None,
            case: None,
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
