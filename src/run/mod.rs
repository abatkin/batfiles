//! The pipeline `sync`, `clone`'s bootstrap, and the apply commands share:
//! bootstrap adoption, selection, opening inclusions, assembling the run's list,
//! and executing it through the [`RunContext`] actions read, under the run lock.

mod assemble;
pub(crate) mod bootstrap;
pub(crate) mod clone_list;
mod compose;
pub(crate) mod context;
mod history;
pub(crate) mod inclusion;
pub(crate) mod lock;
mod record;
pub(crate) mod selection;
mod triggers;

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use self::assemble::assemble;
use self::record::{RunList, RunRecord, TopLevelRecord};
use crate::action::{self, PreparedAction};
use crate::env::Environment;
use crate::error::Error;
use crate::filesystem::mode::RunMode;
use crate::location::Roots;
use crate::manifest::Manifest;
use crate::manifest::actions::Action;
use crate::manifest::condition::{Bindings, Exclusion, HostNamespaces};
use crate::manifest::disabled::DisabledItems;
use crate::manifest::file::ManifestFile;
use crate::manifest::item::{ItemAddress, ItemId};
use crate::manifest::release::Forge;
use crate::manifest::remote::{Remote, Tree};
use crate::manifest::template::{EnvAccess, Resolver};
use crate::output::Reporter;
use crate::run::bootstrap::BootstrapDecisions;
use crate::run::clone_list::PreparedList;
use crate::run::context::{DestinationOptions, RunContext};
use crate::run::inclusion::LeafRemotes;
use crate::run::selection::{Disposition, Selection, Target};
use crate::run::triggers::{Triggers, Verdict};
use crate::source::release::cache::ReleaseCache;
use crate::source::remotes::{self, Releases};
use crate::vars::dynamic::{CachePolicy, DynamicVarResolver};
use crate::vars::name::VarName;
use crate::vars::scope::{ManifestVars, VarScope};

/// What a command hands the pipeline: resolved roots and the state root, mode, `--var` values, and destination
/// options, with the session's environment and reporter. Nothing in it depends on the manifest;
/// the pipeline derives a [`RunContext`] from it after loading one.
pub(crate) struct Invocation<'a> {
    pub roots: &'a Roots,
    /// The directory holding [`history::RunHistory`].
    pub state_dir: &'a Path,
    pub mode: RunMode,
    /// `--var` values, in the order they were written.
    pub vars: &'a [(VarName, String)],
    /// Whether to refresh dynamic variables regardless of cache freshness.
    pub refresh_vars: bool,
    /// Content refresh and destination conflict settings.
    pub destination_options: DestinationOptions,
    pub env: &'a Environment,
    pub reporter: &'a Reporter,
}

/// `sync`, and `clone`'s synchronization: bring the home directory to the state the whole
/// manifest describes. `refresh_remotes` fetches every file and archive remote again, current or
/// not. `bootstrap` first adopts the leaf's bootstrap policy, saving it unless the run is a dry
/// run, which plans with it instead.
pub(crate) fn sync(
    invocation: &Invocation<'_>,
    skip_actions: &[String],
    skip_groups: &[String],
    refresh_remotes: bool,
    bootstrap: Option<&BootstrapDecisions>,
) -> Result<(), Error> {
    run_pipeline(
        Target::Everything,
        Skips {
            actions: skip_actions,
            groups: skip_groups,
        },
        RunKind::Sync {
            refresh_remotes,
            bootstrap,
        },
        invocation,
    )?;
    Ok(())
}

/// The `--skip-action` and `--skip-group` values for this run; empty where the
/// command waives them.
struct Skips<'a> {
    actions: &'a [String],
    groups: &'a [String],
}

/// The command a run serves. Decides whether remotes are materialized before
/// assembly and whether a bootstrap writes `disabled.toml` before it is read.
enum RunKind<'a> {
    /// `sync` and `clone`: adopts the bootstrap policy where there is one, then
    /// materializes, fetching every file and archive remote again where
    /// `refresh_remotes` says to.
    Sync {
        refresh_remotes: bool,
        bootstrap: Option<&'a BootstrapDecisions>,
    },
    /// `apply-action` and `apply-group`: use existing materializations and fetch
    /// nothing. `waived` is the address `apply-action` names, whose trigger it waives.
    Apply { waived: Option<&'a ItemAddress> },
}

impl RunKind<'_> {
    /// Whether the command materializes declared remotes before assembly.
    fn materializes(&self) -> bool {
        !matches!(self, Self::Apply { .. })
    }

    /// Whether materializing fetches file and archive remotes that are current.
    fn refreshes_remotes(&self) -> bool {
        matches!(
            self,
            Self::Sync {
                refresh_remotes: true,
                ..
            }
        )
    }

    /// The bootstrap policy to adopt before reading disabled state, if any.
    fn bootstrap(&self) -> Option<&BootstrapDecisions> {
        match self {
            Self::Sync { bootstrap, .. } => *bootstrap,
            Self::Apply { .. } => None,
        }
    }

    /// The address whose trigger the command waives, if any.
    fn waived(&self) -> Option<&ItemAddress> {
        match self {
            Self::Apply { waived } => *waived,
            Self::Sync { .. } => None,
        }
    }
}

/// `apply-action`: carry out the one record named by `id`, whatever the
/// machine-local lists say about it.
pub(crate) fn apply_action(invocation: &Invocation<'_>, id: &str) -> Result<(), Error> {
    let id = ItemAddress::try_from(id.to_owned())?;
    // Direct application still honors inclusion and remote conditions.
    let processed_action_count = run_pipeline(
        Target::Action(&id),
        Skips {
            actions: &[],
            groups: &[],
        },
        RunKind::Apply { waived: Some(&id) },
        invocation,
    )?;

    if processed_action_count == 0 {
        // The target exists; only an inclusion filter can prevent its dispatch here.
        invocation
            .reporter
            .info("nothing to apply: the inclusion that contributed the action did not select it");
    }
    Ok(())
}

/// `apply-group`: carry out the records naming `group` that are not themselves
/// disabled or skipped.
pub(crate) fn apply_group(
    invocation: &Invocation<'_>,
    group: &str,
    skip_actions: &[String],
) -> Result<(), Error> {
    let group = ItemAddress::try_from(group.to_owned())?;
    let processed_action_count = run_pipeline(
        Target::Group(&group),
        Skips {
            actions: skip_actions,
            groups: &[],
        },
        RunKind::Apply { waived: None },
        invocation,
    )?;

    if processed_action_count == 0 {
        invocation.reporter.info(
            "nothing to apply: every action in the group is disabled, skipped, \
             excluded by its own condition, or was not contributed",
        );
    }
    Ok(())
}

/// A prepared execution step. Clone lists in `Run` have already been read and validated.
enum Step<'a> {
    /// Nothing: the record was not requested.
    NotRequested,
    /// Report the exclusion under the record's heading.
    ReportExclusion(&'a RunRecord, &'a Exclusion),
    /// Execute the record.
    Run(&'a RunRecord, PreparedAction<'a>),
}

/// One record of the leaf manifest, prepared.
enum PlannedRecord<'a> {
    /// Any record but an admitted inclusion.
    Step(Step<'a>),
    /// An admitted inclusion's heading and ordered steps, with sources resolved against
    /// `remote`. Steps are empty if its manifest was unread or contributed no records. Its
    /// records' templates resolve against `bindings`, reading `env` as `env` allows.
    Inclusion {
        heading: &'a str,
        address: Option<&'a ItemAddress>,
        remote: &'a ItemId,
        steps: Vec<Step<'a>>,
        bindings: Bindings<'a>,
        env: EnvAccess<'a>,
    },
}

/// Prepare records in declaration order, reading each allowed clone list once and deciding its
/// entries against `selection`. Missing or malformed lists fail before any action writes.
/// Unrequested and excluded lists are not read.
///
/// Bootstrap adoption and remote materialization have already run; their writes are retained on
/// failure. Files that an earlier action would create are not available yet. `remotes` decides
/// whether an inclusion's templates may read `env`.
fn prepare<'a>(
    run_list: &'a RunList,
    selection: &Selection<'_>,
    context: &RunContext<'_>,
    leaf_scope: &'a Rc<VarScope>,
    host: &'a HostNamespaces,
    remotes: &BTreeMap<ItemId, Remote>,
) -> Result<Vec<PlannedRecord<'a>>, Error> {
    let leaf_bindings = Bindings::new(leaf_scope, host);
    run_list
        .top_level
        .iter()
        .map(|top| match top {
            TopLevelRecord::Inclusion {
                record,
                inclusion,
                opened,
            } if record.disposition.is_allowed() => {
                let remote = inclusion.remote();
                let mut steps = Vec::new();
                // An unopened inclusion has no steps, so its bindings go unused.
                let scope = opened.as_ref().map_or(leaf_scope, |opened| &opened.scope);
                let bindings = Bindings::new(scope, host);
                if let Some(opened) = opened {
                    let tree = Tree::Remote(remote);
                    for record in &opened.records {
                        steps.push(step(record, tree, selection, context, &bindings)?);
                    }
                }
                let env = match remotes.get(remote) {
                    Some(declared) if declared.allows_env_templates() => EnvAccess::Allowed,
                    _ => EnvAccess::DeniedBy(remote),
                };
                Ok(PlannedRecord::Inclusion {
                    heading: &record.heading,
                    address: record.address.as_ref(),
                    remote,
                    steps,
                    bindings,
                    env,
                })
            }
            TopLevelRecord::Action(record) | TopLevelRecord::Inclusion { record, .. } => {
                Ok(PlannedRecord::Step(step(
                    record,
                    Tree::Leaf,
                    selection,
                    context,
                    &leaf_bindings,
                )?))
            }
        })
        .collect()
}

/// The step for one record, read from `tree` and decided with `bindings`.
fn step<'a>(
    record: &'a RunRecord,
    tree: Tree<&ItemId>,
    selection: &Selection<'_>,
    context: &RunContext<'_>,
    bindings: &Bindings<'_>,
) -> Result<Step<'a>, Error> {
    Ok(match &record.disposition {
        Disposition::NotRequested => Step::NotRequested,
        Disposition::Excluded(exclusion) => Step::ReportExclusion(record, exclusion),
        Disposition::Allowed | Disposition::AllowedInPart => Step::Run(
            record,
            prepare_action(record, tree, selection, context, bindings)?,
        ),
    })
}

/// Prepare execution inputs for `record`. Clone lists are read from `tree`, with their entries
/// decided by `selection` with `bindings`; other actions use their declaration directly.
fn prepare_action<'a>(
    record: &'a RunRecord,
    tree: Tree<&ItemId>,
    selection: &Selection<'_>,
    context: &RunContext<'_>,
    bindings: &Bindings<'_>,
) -> Result<PreparedAction<'a>, Error> {
    let Action::GitCloneList(list) = &record.action else {
        return Ok(PreparedAction::Declared(&record.action));
    };
    let path = context.source(tree, &list.source)?;
    Ok(PreparedAction::CloneList(PreparedList::prepare(
        list,
        &path,
        record.address.as_ref(),
        |entry| selection.entry_disposition(entry, &record.disposition, bindings),
    )?))
}

/// The address of every addressable entry in the clone lists `plan` prepared.
fn entry_addresses<'a>(plan: &'a [PlannedRecord<'_>]) -> Vec<&'a ItemAddress> {
    plan.iter()
        .flat_map(|planned| match planned {
            PlannedRecord::Step(step) => std::slice::from_ref(step),
            PlannedRecord::Inclusion { steps, .. } => steps.as_slice(),
        })
        .filter_map(|step| match step {
            Step::Run(_, PreparedAction::CloneList(list)) => Some(list.entries()),
            _ => None,
        })
        .flatten()
        .filter_map(|entry| entry.address.as_ref())
        .collect()
}

/// What carrying out one step came to.
#[derive(Default)]
struct Outcome {
    /// Whether the record was dispatched, including an action its trigger passed over.
    dispatched: bool,
    /// Whether the record changed something.
    changed: bool,
}

/// Carry out one step, whose record is read from `tree` and whose templates resolve against
/// `bindings`, reading `env` as `env` allows. An action with a trigger is dispatched only if
/// `triggers` says so. A change, and such an action's success, is recorded there.
fn execute(
    step: &Step<'_>,
    tree: Tree<&ItemId>,
    bindings: &Bindings<'_>,
    env: EnvAccess<'_>,
    context: &RunContext<'_>,
    triggers: &mut Triggers<'_>,
) -> Result<Outcome, Error> {
    match step {
        Step::NotRequested => Ok(Outcome::default()),
        Step::ReportExclusion(record, exclusion) => {
            exclusion.report_heading(context.reporter(), &record.heading);
            Ok(Outcome::default())
        }
        Step::Run(record, prepared) => {
            let reporter = context.reporter();
            reporter.detail(1, &record.heading);
            let passed_over = Outcome {
                dispatched: true,
                changed: false,
            };
            let trigger = record.action.trigger();
            if let Some(trigger) = trigger {
                match triggers.decide(record, trigger, context.mode()) {
                    Verdict::Run => {}
                    Verdict::Skip(reason) => {
                        reporter.detail(1, &format!("not run: {reason}"));
                        return Ok(passed_over);
                    }
                    Verdict::IfChanged(preview) => {
                        reporter.info(&format!("{}: {preview}", record.heading));
                        return Ok(passed_over);
                    }
                }
            }
            let fields = Resolver::new(&record.heading, bindings, env);
            let applied = action::dispatch(prepared, record.declared_in, tree, &fields, context)?;
            if let Some(trigger) = trigger.filter(|_| applied.succeeded) {
                triggers.succeeded(record, trigger);
            }
            if let Some(address) = record.address.as_ref().filter(|_| applied.changed) {
                triggers.changed(address);
            }
            Ok(Outcome {
                dispatched: true,
                changed: applied.changed,
            })
        }
    }
}

/// Load inputs, adopt bootstrap state, materialize remotes, assemble and select records,
/// prepare clone lists, check the target, and execute actions in declaration order. Return the number of
/// dispatched actions, including unchanged actions and dry-run dispatches, but excluding
/// inclusions.
///
/// Dynamic-variable captures and bootstrap state may be saved before selection or preparation
/// fails. Leaf variables resolve before bootstrap adoption; allowed remote variables resolve
/// when their inclusions open.
fn run_pipeline(
    target: Target<'_>,
    skips: Skips<'_>,
    kind: RunKind<'_>,
    invocation: &Invocation<'_>,
) -> Result<usize, Error> {
    let reporter = invocation.reporter;
    let file = invocation.roots.manifest_file()?;
    let manifest = Manifest::load(&file)?;
    let policy = if invocation.refresh_vars {
        CachePolicy::Force
    } else {
        CachePolicy::Auto
    };
    let host = HostNamespaces::capture(invocation.env);
    let dynamic = DynamicVarResolver::new(&invocation.roots.machine, policy, &manifest, reporter);
    let leaf = ManifestVars {
        format: manifest.format,
        values: dynamic.layer(
            &manifest.vars,
            Tree::Leaf,
            invocation.roots.batfiles_repo.clone(),
        ),
    };
    let scope = VarScope::resolve(
        leaf,
        &manifest.data,
        &invocation.roots.machine,
        invocation.env,
        invocation.vars,
        &host,
        reporter,
    )?;
    // Save leaf captures even if a later phase fails.
    dynamic.save();
    scope.report(reporter);
    let bindings = Bindings::new(&scope, &host);

    // Bootstrap defaults come only from the leaf manifest.
    let disabled = match kind.bootstrap() {
        Some(bootstrap) => bootstrap.adopt(
            &manifest.default_disabled,
            &bindings,
            &invocation.roots.machine,
            invocation.mode,
            reporter,
        )?,
        None => DisabledItems::load(&invocation.roots.machine.disabled_path())?,
    };

    let selection = Selection::new(
        target,
        skips.actions,
        skips.groups,
        invocation.env,
        disabled,
        reporter,
    );

    let excluded_remotes = remotes::excluded(&manifest.remotes, &bindings);
    let context = RunContext::new(
        invocation.roots,
        invocation.mode,
        excluded_remotes,
        invocation.destination_options,
        reporter,
    )?;

    // Read before materializing, so that a later failure still records the remotes that changed.
    let mut triggers = Triggers::new(
        invocation.state_dir,
        invocation.mode,
        kind.bootstrap().is_some(),
        kind.waived(),
    )?;
    let loaded = Loaded {
        kind: &kind,
        invocation,
        file: &file,
        remotes: &manifest.remotes,
        forges: &manifest.forges,
        selection: &selection,
        context: &context,
        scope: &scope,
        host: &host,
    };
    let result = loaded.run(manifest.actions, &dynamic, &mut triggers);
    triggers.save(reporter);
    result
}

/// What the pipeline loaded before reading `runs.toml`.
struct Loaded<'a> {
    kind: &'a RunKind<'a>,
    invocation: &'a Invocation<'a>,
    /// The leaf's manifest.
    file: &'a ManifestFile,
    /// The leaf's remote declarations.
    remotes: &'a BTreeMap<ItemId, Remote>,
    /// The leaf's `[forges]`, which its release remotes may name.
    forges: &'a BTreeMap<ItemId, Forge>,
    selection: &'a Selection<'a>,
    context: &'a RunContext<'a>,
    /// The leaf's variables and data.
    scope: &'a Rc<VarScope>,
    host: &'a HostNamespaces,
}

impl Loaded<'_> {
    /// Materialize remotes, assemble and select `actions`, prepare clone lists, check the
    /// target, and execute actions in declaration order, recording changes and successes in
    /// `triggers`. Return the number of dispatched actions, as [`run_pipeline`] does.
    fn run(
        &self,
        actions: Vec<Action>,
        dynamic: &Rc<DynamicVarResolver>,
        triggers: &mut Triggers<'_>,
    ) -> Result<usize, Error> {
        let Self {
            kind,
            invocation,
            file,
            remotes,
            forges,
            selection,
            context,
            scope,
            host,
        } = *self;
        let reporter = invocation.reporter;
        let bindings = Bindings::new(scope, host);

        // Materializations must exist before opening inclusions and preparing clone lists.
        if kind.materializes() {
            let mut releases = Releases::new(
                forges,
                host.facts(),
                invocation
                    .roots
                    .machine
                    .cache_dir
                    .join(ReleaseCache::FILE_NAME),
            );
            context.materialize(
                remotes,
                &bindings,
                &mut releases,
                kind.refreshes_remotes(),
                |remote| triggers.remote_changed(remote),
            )?;
        }

        let run_list = assemble(
            actions,
            LeafRemotes {
                declared: remotes,
                format: file.format,
            },
            selection,
            context,
            scope,
            host,
            dynamic,
        );
        // Save earlier inclusions' captures even if a later inclusion failed.
        dynamic.save();
        let run_list = run_list?;

        let plan = prepare(&run_list, selection, context, scope, host, remotes)?;
        // Included addresses are known only after assembly, and entry addresses after preparation.
        let list_entries = entry_addresses(&plan);
        run_list.warn_unmatched(selection, &list_entries, reporter);
        let entry_found = list_entries.iter().any(|address| selection.names(address));
        if let Some(error) =
            run_list.unmatched_target_error(selection, file.path.clone(), entry_found)
        {
            return Err(error);
        }

        let mut processed_action_count = 0;

        for prepared in &plan {
            match prepared {
                PlannedRecord::Step(step) => {
                    let outcome = execute(
                        step,
                        Tree::Leaf,
                        &bindings,
                        EnvAccess::Allowed,
                        context,
                        triggers,
                    )?;
                    processed_action_count += usize::from(outcome.dispatched);
                }
                PlannedRecord::Inclusion {
                    heading,
                    address,
                    remote,
                    steps,
                    bindings,
                    env,
                } => {
                    reporter.detail(1, heading);
                    for step in steps {
                        let outcome = execute(
                            step,
                            Tree::Remote(remote),
                            bindings,
                            *env,
                            context,
                            triggers,
                        )?;
                        processed_action_count += usize::from(outcome.dispatched);
                        // A contributed record's change is its inclusion's too.
                        if let Some(address) = address.filter(|_| outcome.changed) {
                            triggers.changed(address);
                        }
                    }
                }
            }
        }
        Ok(processed_action_count)
    }
}
