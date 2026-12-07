//! Resolve dynamic variables by running commands, looking up releases, or reading
//! `dynamic-vars.toml`. Commands may have side effects; both kinds capture during dry runs too.
//! See [command execution](../../../docs/environment.md#how-dynamic-commands-are-run).

mod cache;
mod command;
mod lookup;
mod resolve;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use jiff::Timestamp;

use self::cache::Provenance;
pub(crate) use self::cache::{CachedVar, DynamicVarCache};
use self::command::ResolvedCommand;
pub(crate) use self::resolve::{
    CachePolicy, DEFAULT_CACHE, DynamicValueState, DynamicVarKey, MissingValueReason,
    ResolvedDynamicVar, age,
};
use self::resolve::{Capture, Limits, PendingDeclaration, resolve};
use crate::error::Error;
use crate::location::MachineRoots;
use crate::manifest::check::ValueRule;
use crate::manifest::condition::{Bindings, HostNamespaces};
use crate::manifest::item::ItemId;
use crate::manifest::remote::Remote;
use crate::manifest::remote::Tree;
use crate::manifest::template::{EnvAccess, TemplateString};
use crate::manifest::trigger::RunCommand;
use crate::manifest::vars::{CasePayload, CommandSpec, DynamicSource, DynamicVarSpec, VarSpec};
use crate::output::Reporter;
use crate::vars::cases::{Case, CaseDeclaration, Payload};
use crate::vars::name::VarName;
use crate::vars::scope::{NoValue, VarScope, VarValue};

/// `github-url`'s default.
const DEFAULT_GITHUB_URL: &str = "https://github.com";

/// Resolve each resolution of a dynamic declaration at most once per command, sharing it across
/// inclusions whose fields resolve alike. Scopes share one resolver by handle; each evaluates
/// its own declarations' fields and hands the resolver the result. Load the cache once and save
/// only captured values.
///
/// No borrow of the mutable state is held across a read of a variable.
pub(crate) struct DynamicVarResolver {
    settings: Settings,
    state: RefCell<State>,
}

/// What the resolver works with, fixed for the command.
struct Settings {
    path: PathBuf,
    policy: CachePolicy,
    /// The remotes whose command declarations may run.
    allowed: BTreeSet<ItemId>,
    reporter: Reporter,
}

/// What the resolver has loaded and captured so far.
#[derive(Default)]
struct State {
    cache: Option<DynamicVarCache>,
    /// Each declaration's resolutions so far, by what their fields resolved to and the limits
    /// they were captured under.
    resolved: BTreeMap<DynamicVarKey, Vec<(Provenance, Limits, ResolvedDynamicVar)>>,
    /// Whether anything was captured since the last save.
    changed: bool,
    /// Remotes already reported as not allowed to run their commands.
    refused: BTreeSet<ItemId>,
}

/// Where a manifest's `[vars]` came from, shared by its dynamic declarations.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ManifestSource {
    /// The tree that declared them.
    pub tree: Tree<ItemId>,
    /// That repository's root, where its commands run.
    pub root: PathBuf,
}

/// One manifest's dynamic declaration, not yet resolved.
#[derive(Clone)]
pub(crate) struct DynamicDeclaration {
    name: VarName,
    spec: DynamicVarSpec,
    source: Rc<ManifestSource>,
    resolver: Rc<DynamicVarResolver>,
}

impl DynamicDeclaration {
    /// What the declaration resolves to in `scope`, its declaring scope, with the variables its
    /// fields read directly. Each field is evaluated there against `host`, reading `env` as
    /// `env` permits, in order: `command` or each of its elements, or `github-release` then
    /// `github-url`. The first that fails leaves the declaration with no value and no capture.
    /// Otherwise the resolution is captured once per command, then served from the resolver's
    /// memo.
    ///
    /// Every variable a field reads must already be evaluated in `scope`.
    pub fn resolve(
        &self,
        scope: &Rc<VarScope>,
        host: &HostNamespaces,
        env: EnvAccess<'_>,
    ) -> (ResolvedDynamicVar, BTreeSet<String>) {
        let mut fields = Fields {
            scope,
            host,
            env,
            reads: BTreeSet::new(),
        };
        let resolved = match self.capture(&mut fields) {
            Ok(capture) => self.resolver.resolve(self, capture),
            Err(reason) => ResolvedDynamicVar {
                value: None,
                kind: self.kind(),
                state: DynamicValueState::Missing(MissingValueReason::FieldFailed(reason)),
            },
        };
        (resolved, fields.reads)
    }

    /// The variables the declaration's fields read by name.
    pub fn variables(&self) -> BTreeSet<&str> {
        self.templates()
            .iter()
            .flat_map(|template| template.variables())
            .collect()
    }

    /// Every template field, in evaluation order.
    fn templates(&self) -> Vec<&TemplateString> {
        match &self.spec.source {
            DynamicSource::Command(command) => command.command.parts().iter().collect(),
            DynamicSource::GithubRelease(release) => std::iter::once(&release.repository)
                .chain(&release.github_url)
                .collect(),
        }
    }

    /// The field naming the declaration's source: `command` or `github-release`.
    fn kind(&self) -> &'static str {
        match &self.spec.source {
            DynamicSource::Command(_) => "command",
            DynamicSource::GithubRelease(_) => "github-release",
        }
    }

    /// The capture the declaration's fields resolve to through `fields`, or why the first that
    /// fails has no value.
    fn capture(&self, fields: &mut Fields<'_, '_>) -> Result<Capture<'_>, NoValue> {
        Ok(match &self.spec.source {
            DynamicSource::Command(source) => {
                let mut part = |template: &TemplateString| {
                    fields.evaluate("command", template, ValueRule::Text)
                };
                let command = match &source.command {
                    RunCommand::Shell(line) => CommandSpec::Shell(part(line)?),
                    RunCommand::Args(args) => {
                        CommandSpec::Args(args.iter().map(part).collect::<Result<_, _>>()?)
                    }
                };
                Capture::Command {
                    spec: ResolvedCommand {
                        command,
                        capture: source.capture,
                        command_timeout: source.command_timeout,
                    },
                    cwd: &self.source.root,
                }
            }
            DynamicSource::GithubRelease(release) => {
                let repository = fields.evaluate(
                    "github-release",
                    &release.repository,
                    ValueRule::GithubRepository,
                )?;
                let host = match &release.github_url {
                    Some(url) => {
                        let url = fields.evaluate("github-url", url, ValueRule::ReleaseHost)?;
                        url.strip_suffix('/').unwrap_or(&url).to_owned()
                    }
                    None => DEFAULT_GITHUB_URL.to_owned(),
                };
                Capture::Lookup {
                    repository,
                    host,
                    timeout: release.timeout,
                }
            }
        })
    }

    /// Read the cache, once per command, so that a malformed one fails before anything is
    /// captured.
    pub fn load_cache(&self) -> Result<(), Error> {
        self.resolver.load_cache()
    }

    fn identity(&self) -> DynamicVarKey {
        DynamicVarKey {
            tree: self.source.tree.clone(),
            name: self.name.clone(),
        }
    }
}

impl fmt::Debug for DynamicDeclaration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynamicDeclaration")
            .field("identity", &self.identity())
            .field("spec", &self.spec)
            .finish_non_exhaustive()
    }
}

/// What a declaration's fields are evaluated against, and every variable they read so far.
struct Fields<'a, 'b> {
    scope: &'a Rc<VarScope>,
    host: &'a HostNamespaces,
    env: EnvAccess<'b>,
    reads: BTreeSet<String>,
}

impl Fields<'_, '_> {
    /// `template`, written in `field`, evaluated and checked against `rule`, or the reason the
    /// declaration has no value, naming `field` and the variables it read directly.
    fn evaluate(
        &mut self,
        field: &'static str,
        template: &TemplateString,
        rule: ValueRule,
    ) -> Result<String, NoValue> {
        let bindings = Bindings::new(self.scope, self.host);
        let value = template.evaluate(rule, &bindings, self.env);
        let reads = bindings.reads();
        let value = value
            .map(Cow::into_owned)
            .map_err(|error| NoValue::field(field, &error, &reads));
        self.reads.extend(reads);
        value
    }
}

/// Declarations are equal when they are the same manifest's same declaration.
impl PartialEq for DynamicDeclaration {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.spec == other.spec && self.source == other.source
    }
}

impl Eq for DynamicDeclaration {}

impl DynamicVarResolver {
    /// Create a resolver that treats cache entries by `policy`. The leaf's `remotes` decide which
    /// remotes may run dynamic commands.
    pub fn new(
        state: &MachineRoots,
        policy: CachePolicy,
        remotes: &BTreeMap<ItemId, Remote>,
        reporter: &Reporter,
    ) -> Rc<Self> {
        Rc::new(Self {
            settings: Settings {
                path: state.dynamic_vars_cache_path(),
                policy,
                allowed: remotes
                    .iter()
                    .filter(|(_, remote)| remote.allows_dynamic_vars())
                    .map(|(id, _)| id.clone())
                    .collect(),
                reporter: reporter.clone(),
            },
            state: RefCell::default(),
        })
    }

    /// Build a variable layer from the `[vars]` of the manifest in `tree`, rooted at `root`.
    /// Dynamic declarations are resolved, and cases chosen, only when the scope that declares
    /// them is primed.
    ///
    /// A remote without permission to run commands does not declare its command declarations,
    /// which are reported at `-v`. It does declare a variable whose cases include a command,
    /// which has no value if that case is chosen.
    pub fn layer(
        self: &Rc<Self>,
        vars: &BTreeMap<VarName, VarSpec>,
        tree: Tree<ItemId>,
        root: PathBuf,
    ) -> BTreeMap<VarName, VarValue> {
        let refused = match &tree {
            Tree::Remote(remote) if !self.settings.allowed.contains(remote) => Some(remote.clone()),
            _ => None,
        };
        let source = Rc::new(ManifestSource { tree, root });
        let mut unrun = Vec::new();
        let layer = vars
            .iter()
            .filter_map(|(name, spec)| {
                let declaration = |spec: &DynamicVarSpec| DynamicDeclaration {
                    name: name.clone(),
                    spec: spec.clone(),
                    source: Rc::clone(&source),
                    resolver: Rc::clone(self),
                };
                let value = match spec {
                    VarSpec::Static(value) => VarValue::written(value),
                    VarSpec::Dynamic(spec) => {
                        if refused.is_some() && matches!(spec.source, DynamicSource::Command(_)) {
                            unrun.push(format!("`{name}`"));
                            return None;
                        }
                        VarValue::Dynamic(declaration(spec))
                    }
                    VarSpec::Cases(cases) => VarValue::Cases(CaseDeclaration::new(
                        cases
                            .iter()
                            .map(|case| Case {
                                when: case.when.clone(),
                                payload: match &case.payload {
                                    CasePayload::Value(value) => Payload::Value(value.clone()),
                                    CasePayload::Dynamic(spec) => match (&refused, &spec.source) {
                                        (Some(remote), DynamicSource::Command(_)) => {
                                            Payload::Refused {
                                                declaration: declaration(spec),
                                                remote: remote.clone(),
                                            }
                                        }
                                        _ => Payload::Dynamic(declaration(spec)),
                                    },
                                },
                            })
                            .collect(),
                    )),
                };
                Some((name.clone(), value))
            })
            .collect();
        if let Some(remote) = refused {
            self.refuse(remote, &unrun);
        }
        layer
    }

    /// Report at `-v`, once per remote, the command declarations `unrun` that `remote` does not
    /// declare because it may not run commands.
    fn refuse(&self, remote: ItemId, unrun: &[String]) {
        if unrun.is_empty() {
            return;
        }
        let reported = !self.state.borrow_mut().refused.insert(remote.clone());
        if reported {
            return;
        }
        self.settings.reporter.detail(
            1,
            &format!(
                "remote `{remote}` is not allowed to run dynamic-variable commands, so it \
                 does not declare {}; set `allow-dynamic-vars = true` on it to run them",
                unrun.join(", ")
            ),
        );
    }

    /// Read the cache unless it is already loaded.
    fn load_cache(&self) -> Result<(), Error> {
        let mut state = self.state.borrow_mut();
        if state.cache.is_none() {
            state.cache = Some(DynamicVarCache::load(&self.settings.path)?);
        }
        Ok(())
    }

    /// Resolve `declaration`, its fields resolved to `capture`, according to policy, once per
    /// command for each distinct resolution. A cache that cannot be read leaves the declaration
    /// with no value; [`Self::load_cache`] reports it first.
    fn resolve(
        &self,
        declaration: &DynamicDeclaration,
        capture: Capture<'_>,
    ) -> ResolvedDynamicVar {
        let identity = declaration.identity();
        let provenance = capture.provenance();
        let limits = capture.limits(declaration.spec.cache);
        let memoized = self
            .state
            .borrow()
            .resolved
            .get(&identity)
            .and_then(|resolutions| {
                resolutions
                    .iter()
                    .find(|(resolved, within, _)| *resolved == provenance && *within == limits)
                    .map(|(_, _, var)| var.clone())
            });
        if let Some(resolved) = memoized {
            return resolved;
        }
        let pending = PendingDeclaration {
            identity: identity.clone(),
            capture,
            cache: declaration.spec.cache,
            policy: self.settings.policy,
        };

        // Running the capture reads no variable, so the state may stay borrowed.
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let cache = match &mut state.cache {
            Some(cache) => cache,
            None => match DynamicVarCache::load(&self.settings.path) {
                Ok(cache) => state.cache.insert(cache),
                Err(error) => {
                    return ResolvedDynamicVar {
                        value: None,
                        kind: pending.capture.kind(),
                        state: DynamicValueState::Missing(MissingValueReason::CaptureFailed(
                            error.to_string(),
                        )),
                    };
                }
            },
        };
        let resolution = resolve(&pending, cache, Timestamp::now, &self.settings.reporter);
        state.changed |= resolution.changed;
        state.resolved.entry(identity).or_default().push((
            provenance,
            limits,
            resolution.var.clone(),
        ));
        resolution.var
    }

    /// Write the cache if anything was captured since the last save. A cache
    /// that cannot be written warns rather than fails: the captured values
    /// still serve this run.
    pub fn save(&self) {
        let mut state = self.state.borrow_mut();
        let Some(cache) = state.cache.as_ref().filter(|_| state.changed) else {
            return;
        };
        if let Err(error) = cache.save(&self.settings.path) {
            self.settings.reporter.warn(&format!(
                "{error}; dynamic variables captured by this run are not cached"
            ));
        }
        state.changed = false;
    }
}
