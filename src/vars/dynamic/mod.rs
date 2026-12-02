//! Resolve dynamic variables by running commands, looking up releases, or reading
//! `dynamic-vars.toml`. Commands may have side effects; both kinds capture during dry runs too.
//! See [command execution](../../../docs/environment.md#how-dynamic-commands-are-run).

mod cache;
mod command;
mod lookup;
mod resolve;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use jiff::Timestamp;

pub(crate) use self::cache::{CachedVar, DynamicVarCache};
pub(crate) use self::resolve::{
    CachePolicy, DynamicValueState, DynamicVarKey, ResolvedDynamicVar, age,
};
use self::resolve::{Capture, MissingValueReason, PendingDeclaration, resolve};
use crate::error::Error;
use crate::location::MachineRoots;
use crate::manifest::check::ValueRule;
use crate::manifest::condition::{Bindings, HostNamespaces};
use crate::manifest::item::ItemId;
use crate::manifest::remote::Remote;
use crate::manifest::remote::Tree;
use crate::manifest::template::EnvAccess;
use crate::manifest::vars::{DynamicSource, DynamicVarSpec, GithubReleaseSource, VarSpec};
use crate::output::{Reporter, quoted_value};
use crate::vars::name::VarName;
use crate::vars::scope::{VarScope, VarValue};

/// `github-url`'s default.
const DEFAULT_GITHUB_URL: &str = "https://github.com";

/// Resolve each dynamic declaration at most once per command, sharing remote results across
/// inclusions. Scopes share one resolver by handle and resolve a declaration when they look it
/// up. Load the cache once and save only captured values.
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
    /// The remotes whose `github-url` templates may read `env`.
    env_templates: BTreeSet<ItemId>,
    /// The `env` and `facts` a `github-url` reads.
    host: HostNamespaces,
    reporter: Reporter,
}

/// What the resolver has loaded and captured so far.
#[derive(Default)]
struct State {
    cache: Option<DynamicVarCache>,
    resolved: BTreeMap<DynamicVarKey, ResolvedDynamicVar>,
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
    /// What the declaration resolves to: captured once per command, then served from the
    /// resolver's memo.
    pub fn resolve(&self) -> ResolvedDynamicVar {
        self.resolver.resolve(self)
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

/// Declarations are equal when they are the same manifest's same declaration.
impl PartialEq for DynamicDeclaration {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.spec == other.spec && self.source == other.source
    }
}

impl Eq for DynamicDeclaration {}

impl DynamicVarResolver {
    /// Create a resolver that treats cache entries by `policy`. The leaf's `remotes` decide which
    /// remotes may run dynamic commands and which may read `env` in a `github-url`; `host` holds
    /// what a `github-url` reads.
    pub fn new(
        state: &MachineRoots,
        policy: CachePolicy,
        remotes: &BTreeMap<ItemId, Remote>,
        host: &HostNamespaces,
        reporter: &Reporter,
    ) -> Rc<Self> {
        let having = |permission: fn(&Remote) -> bool| {
            remotes
                .iter()
                .filter(|(_, remote)| permission(remote))
                .map(|(id, _)| id.clone())
                .collect()
        };
        Rc::new(Self {
            settings: Settings {
                path: state.dynamic_vars_cache_path(),
                policy,
                allowed: having(Remote::allows_dynamic_vars),
                env_templates: having(Remote::allows_env_templates),
                host: host.clone(),
                reporter: reporter.clone(),
            },
            state: RefCell::default(),
        })
    }

    /// Build a variable layer from the `[vars]` of the manifest in `tree`, rooted at `root`.
    /// Dynamic declarations are resolved only when a scope looks them up.
    ///
    /// A remote without permission to run commands does not declare its command declarations,
    /// which are reported at `-v`.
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
                let value = match spec {
                    VarSpec::Static(value) => VarValue::written(value),
                    VarSpec::Dynamic(spec) => {
                        if refused.is_some() && matches!(spec.source, DynamicSource::Command(_)) {
                            unrun.push(format!("`{name}`"));
                            return None;
                        }
                        VarValue::Dynamic(DynamicDeclaration {
                            name: name.clone(),
                            spec: spec.clone(),
                            source: Rc::clone(&source),
                            resolver: Rc::clone(self),
                        })
                    }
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

    /// Resolve `declaration` according to policy, once per command. A cache that cannot be
    /// read leaves the declaration with no value; [`Self::load_cache`] reports it first.
    fn resolve(&self, declaration: &DynamicDeclaration) -> ResolvedDynamicVar {
        let identity = declaration.identity();
        if let Some(resolved) = self.state.borrow().resolved.get(&identity) {
            return resolved.clone();
        }
        let source = &declaration.source;
        let capture = match &declaration.spec.source {
            DynamicSource::Command(command) => Capture::Command {
                spec: command,
                cwd: &source.root,
            },
            DynamicSource::GithubRelease(release) => Capture::Lookup {
                spec: release,
                host: self.github_url(release, &source.tree),
            },
        };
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
        state.resolved.insert(identity, resolution.var.clone());
        resolution.var
    }

    /// The host a release declaration in `tree` asks: its `github-url`, evaluated against `env`
    /// and `facts` alone, with one trailing `/` removed. A failure names the field and its
    /// template, never the value.
    fn github_url(
        &self,
        release: &GithubReleaseSource,
        tree: &Tree<ItemId>,
    ) -> Result<String, String> {
        let Some(url) = &release.github_url else {
            return Ok(DEFAULT_GITHUB_URL.to_owned());
        };
        let env = match tree {
            Tree::Remote(remote) if !self.settings.env_templates.contains(remote) => {
                EnvAccess::DeniedBy(remote)
            }
            _ => EnvAccess::Allowed,
        };
        // Manifest validation refuses a `github-url` reading any variable, so none are bound.
        let no_variables = Rc::new(VarScope::stack(
            BTreeMap::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            &[],
        ));
        let bindings = Bindings::new(&no_variables, &self.settings.host);
        match url.evaluate(ValueRule::ReleaseHost, &bindings, env) {
            Ok(resolved) => Ok(resolved.strip_suffix('/').unwrap_or(&resolved).to_owned()),
            // A template that could hold credentials is not quoted.
            Err(error) if ValueRule::ReleaseHost.may_show(url.source()) => Err(format!(
                "`github-url` {} {error}",
                quoted_value(url.source())
            )),
            Err(error) => Err(format!("`github-url` {error}")),
        }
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
