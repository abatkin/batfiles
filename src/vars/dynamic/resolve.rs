//! Resolve a dynamic declaration using cache freshness, provenance, and refresh policy, with
//! warnings when a failure falls back on another value. See [cache
//! behavior](../../../docs/state.md#freshness-and-refresh-behavior).

use std::fmt;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;

use super::cache::{CachedVar, DynamicVarCache, Provenance};
use super::command::{self, CaptureError, CaptureOutcome, ResolvedCommand};
use super::lookup::{self, LookupError};
use crate::manifest::duration::FriendlyDuration;
use crate::manifest::item::ItemId;
use crate::manifest::remote::Tree;
use crate::output::Reporter;
use crate::vars::name::VarName;
use crate::vars::scope::NoValue;

/// `cache`'s default.
pub(crate) const DEFAULT_CACHE: Duration = Duration::from_secs(24 * 60 * 60);

/// What an age below a second reads as.
const JUST_NOW: &str = "just now";

/// Resolve one declaration, capturing its value as required by policy and updating `cache`
/// with a successful capture.
///
/// The entry under the declaration's key whose `from` is this resolution's fingerprint is
/// its entry; entries recorded for other resolutions count as absent. One marked stale is stale
/// at any age. Call `now` once to check cache freshness and again to timestamp a capture.
/// A capture that fails and falls back on a cached value, or on an assumed `false`, warns
/// through `reporter`; one that leaves no value is silent, and its state carries the reason.
/// Quiet mode also suppresses child stderr.
pub(crate) fn resolve(
    declaration: &PendingDeclaration<'_>,
    cache: &mut DynamicVarCache,
    now: impl Fn() -> Timestamp,
    reporter: &Reporter,
) -> DynamicVarResolution {
    let judged_at = now();
    let identity = &declaration.identity;
    let kind = declaration.capture.kind();
    let key = identity.cache_key();
    let from = declaration.capture.provenance().fingerprint();
    let entries = cache
        .entries
        .get(&key)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let matching = entries.iter().find(|entry| entry.from == from);
    let resolution = |value, state| DynamicVarResolution {
        var: ResolvedDynamicVar { value, kind, state },
        changed: false,
    };

    let (entry, cached) = match matching {
        Some(entry) => {
            let age = age_of(entry.captured_at, judged_at);
            let state = if entry.stale {
                CacheEntryState::Stale { age, marked: true }
            } else if is_fresh(entry.captured_at, declaration.cache, judged_at) {
                CacheEntryState::Fresh(age)
            } else {
                CacheEntryState::Stale { age, marked: false }
            };
            (state, Some(entry.value.clone()))
        }
        None if entries.is_empty() => (CacheEntryState::Absent, None),
        None => (CacheEntryState::OtherDeclaration, None),
    };

    if !runs(declaration.policy, entry) {
        let state = match entry {
            CacheEntryState::Fresh(age) => DynamicValueState::Fresh { age },
            CacheEntryState::Stale { age, marked } => DynamicValueState::Stale { age, marked },
            CacheEntryState::Absent => DynamicValueState::Missing(MissingValueReason::NoCacheEntry),
            CacheEntryState::OtherDeclaration => {
                DynamicValueState::Missing(MissingValueReason::OtherDeclaration)
            }
        };
        return resolution(cached, state);
    }

    match declaration.capture.run(reporter.is_quiet()) {
        Outcome::Captured(value) => {
            // Timestamp the capture after it completes; a capture can outlast the cache
            // duration. The new entry is unmarked and replaces this resolution's.
            let captured = CachedVar {
                value: value.clone(),
                captured_at: now(),
                stale: false,
                from,
            };
            let entries = cache.entries.entry(key).or_default();
            match entries.iter_mut().find(|entry| entry.from == captured.from) {
                Some(entry) => *entry = captured,
                None => entries.push(captured),
            }
            DynamicVarResolution {
                changed: true,
                ..resolution(Some(value), DynamicValueState::Refreshed)
            }
        }
        // A failed status-command launch overrides cached values for this run, without
        // updating the cache.
        Outcome::Assumed { value, reason } => {
            reporter.warn(&warning(identity, &reason, Fallback::Assumed));
            resolution(Some(value), DynamicValueState::Assumed)
        }
        // A failed capture leaves the entry, and any mark, for a later retry.
        Outcome::Failed(error) => match entry {
            CacheEntryState::Fresh(age) | CacheEntryState::Stale { age, .. } => {
                reporter.warn(&warning(identity, &error, Fallback::Cached(age)));
                resolution(cached, DynamicValueState::Retained { age })
            }
            CacheEntryState::Absent | CacheEntryState::OtherDeclaration => {
                resolution(None, failed(&error))
            }
        },
    }
}

/// The state of a declaration whose capture failed with nothing usable cached.
fn failed(error: &Failure) -> DynamicValueState {
    let reason = match error {
        // A command's failure reads as a clause following `command`.
        Failure::Command(error) => format!("command {error}"),
        Failure::Lookup(_) => format!("github-release failed: {error}"),
    };
    DynamicValueState::Missing(MissingValueReason::CaptureFailed(reason))
}

/// One resolution of a declaration, its fields evaluated.
#[derive(Debug, Clone)]
pub(crate) struct PendingDeclaration<'a> {
    pub identity: DynamicVarKey,
    pub capture: Capture<'a>,
    /// The declaration's `cache` duration.
    pub cache: Option<FriendlyDuration>,
    /// How this declaration treats its cache entry.
    pub policy: CachePolicy,
}

/// How one resolution of a declaration captures its value.
#[derive(Debug, Clone)]
pub(crate) enum Capture<'a> {
    /// Run a resolved command in `cwd`, the declaring repository's root.
    Command {
        spec: ResolvedCommand,
        cwd: &'a Path,
    },
    /// Look up `repository`'s latest release, asking `host`: the resolved `github-url` with no
    /// trailing `/`.
    Lookup {
        repository: String,
        host: String,
        timeout: Option<FriendlyDuration>,
    },
}

impl Capture<'_> {
    /// The field naming the source, as listings and messages call it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Command { .. } => "command",
            Self::Lookup { .. } => "github-release",
        }
    }

    /// The `cache` duration and timeout this resolution is judged and captured by, `cache`
    /// being its declaration's, with their defaults applied.
    pub fn limits(&self, cache: Option<FriendlyDuration>) -> Limits {
        let timeout = match self {
            Self::Command { spec, .. } => spec.command_timeout.map(FriendlyDuration::get),
            Self::Lookup { timeout, .. } => timeout.map(FriendlyDuration::get),
        };
        Limits {
            cache: cache.map_or(DEFAULT_CACHE, FriendlyDuration::get),
            timeout: timeout.unwrap_or(match self {
                Self::Command { .. } => command::DEFAULT_TIMEOUT,
                Self::Lookup { .. } => lookup::DEFAULT_TIMEOUT,
            }),
        }
    }

    /// What an entry captured by this resolution records.
    pub fn provenance(&self) -> Provenance {
        match self {
            Self::Command { spec, .. } => Provenance::Command {
                command: spec.command.clone(),
                capture: spec.capture,
            },
            Self::Lookup {
                repository, host, ..
            } => Provenance::Release {
                repository: repository.clone(),
                host: host.clone(),
            },
        }
    }

    /// Capture the value. `quiet` suppresses a command's stderr.
    fn run(&self, quiet: bool) -> Outcome {
        match self {
            Self::Command { spec, cwd } => match command::capture(spec, cwd, quiet) {
                CaptureOutcome::Captured(value) => Outcome::Captured(value),
                CaptureOutcome::Assumed { value, reason } => Outcome::Assumed { value, reason },
                CaptureOutcome::Failed(error) => Outcome::Failed(Failure::Command(error)),
            },
            Self::Lookup {
                repository,
                host,
                timeout,
            } => {
                let timeout = timeout.map_or(lookup::DEFAULT_TIMEOUT, FriendlyDuration::get);
                match lookup::lookup(repository, host, timeout) {
                    Ok(tag) => Outcome::Captured(tag),
                    Err(error) => Outcome::Failed(Failure::Lookup(error)),
                }
            }
        }
    }
}

/// How long a resolution's entry stays fresh, and how long its capture may take. Two resolutions
/// with equal provenance share one capture in a command only if these agree too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    cache: Duration,
    timeout: Duration,
}

/// What one capture produced.
enum Outcome {
    Captured(String),
    /// A status command that could not start: `value` for this run, never cached.
    Assumed {
        value: String,
        reason: CaptureError,
    },
    Failed(Failure),
}

/// Why a declaration produced no value. Displays as a clause following its name.
#[derive(Debug)]
enum Failure {
    Command(CaptureError),
    Lookup(LookupError),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(error) => error.fmt(f),
            Self::Lookup(error) => error.fmt(f),
        }
    }
}

/// Which declaration a value came from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DynamicVarKey {
    /// The declaring tree: the leaf, or a remote by its key in the leaf's `[remotes]`.
    pub tree: Tree<ItemId>,
    pub name: VarName,
}

impl DynamicVarKey {
    /// The entry's key in `dynamic-vars.toml`: the bare name for a leaf
    /// declaration, `remote:<remote-id>.<name>` for a remote's.
    pub fn cache_key(&self) -> String {
        match &self.tree {
            Tree::Remote(remote) => format!("remote:{remote}.{}", self.name),
            Tree::Leaf => self.name.to_string(),
        }
    }

    /// Read an entry's key in `dynamic-vars.toml`, the inverse of [`Self::cache_key`]. Any
    /// other spelling fails, naming the key.
    pub fn from_cache_key(key: &str) -> Result<Self, String> {
        let parsed = match key.strip_prefix("remote:") {
            Some(rest) => rest.split_once('.').and_then(|(remote, name)| {
                Some(Self {
                    tree: Tree::Remote(ItemId::try_from(remote.to_owned()).ok()?),
                    name: VarName::try_from(name.to_owned()).ok()?,
                })
            }),
            None => VarName::try_from(key.to_owned()).ok().map(|name| Self {
                tree: Tree::Leaf,
                name,
            }),
        };
        parsed.ok_or_else(|| {
            format!(
                "`{key}` is not a cache key: a leaf entry's key is a variable name, and a \
                 remote's is `remote:<remote-id>.<name>`"
            )
        })
    }
}

/// How a message names the declaration: `name`, or `remote.name`.
impl fmt::Display for DynamicVarKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.tree {
            Tree::Remote(remote) => write!(f, "{remote}.{}", self.name),
            Tree::Leaf => self.name.fmt(f),
        }
    }
}

/// How entries that are fresh, stale, or absent are treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CachePolicy {
    /// Use a fresh entry; run a stale or absent one.
    Auto,
    /// Run regardless of freshness.
    Force,
    /// Run nothing and write nothing.
    Never,
}

/// A resolved declaration and whether the cache changed.
#[derive(Debug)]
pub(crate) struct DynamicVarResolution {
    pub var: ResolvedDynamicVar,
    /// Whether the cache entry was updated, including by a capture with an unchanged value.
    pub changed: bool,
}

/// One declaration's outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedDynamicVar {
    /// `None` when nothing produced a value and nothing was cached.
    pub value: Option<String>,
    /// The field naming the declaration's source: `command` or `github-release`.
    pub kind: &'static str,
    pub state: DynamicValueState,
}

impl ResolvedDynamicVar {
    /// How a listing describes the value, after the declaration's origin.
    pub fn describe(&self) -> String {
        self.state.describe(self.kind)
    }
}

/// How a dynamic variable's value was obtained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DynamicValueState {
    /// Inside its `cache` duration; nothing ran.
    Fresh { age: Duration },
    /// Captured; the entry was written.
    Refreshed,
    /// The capture failed; the cached value, fresh or stale, is kept.
    Retained { age: Duration },
    /// A status capture that could not be started, so `"false"` for this run.
    Assumed,
    /// No value.
    Missing(MissingValueReason),
    /// The never policy over a stale entry; `marked` when `vars refresh` marked it, whatever
    /// its age.
    Stale { age: Duration, marked: bool },
}

impl DynamicValueState {
    /// Whether the never policy kept this declaration from being captured: its entry was stale,
    /// absent, or another declaration's.
    pub fn uncaptured(&self) -> bool {
        matches!(
            self,
            Self::Stale { .. }
                | Self::Missing(
                    MissingValueReason::NoCacheEntry | MissingValueReason::OtherDeclaration
                )
        )
    }

    /// How a listing describes the state of a declaration whose source is `kind`, after the
    /// declaration's origin.
    fn describe(&self, kind: &str) -> String {
        match self {
            Self::Fresh { age } => ago(*age),
            Self::Refreshed => kind.to_owned(),
            Self::Retained { age } => format!("{kind} failed, {}", ago(*age)),
            Self::Assumed => format!("{kind} could not start"),
            Self::Missing(MissingValueReason::CaptureFailed(reason)) => reason.clone(),
            Self::Missing(MissingValueReason::FieldFailed(reason)) => reason.to_string(),
            Self::Missing(MissingValueReason::NoCacheEntry) => "not cached".to_owned(),
            Self::Missing(MissingValueReason::OtherDeclaration) => {
                "cached for a different declaration".to_owned()
            }
            Self::Stale { age, marked } => {
                let marked = if *marked { "marked " } else { "" };
                format!("{marked}stale, {}", ago(*age))
            }
        }
    }
}

/// The ways a declaration ends up with no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MissingValueReason {
    /// A capture failed, or could not be made, and nothing usable was cached: why, naming the
    /// source, such as `command exited with status 3`.
    CaptureFailed(String),
    /// A field failed to evaluate, or resolved to a value its rule refuses, so there was no
    /// resolution to capture or to look up: why, naming the field, such as `` command reads
    /// `vault`: not cached ``.
    FieldFailed(NoValue),
    /// The never policy found no entry.
    NoCacheEntry,
    /// The never policy found entries under the key, but none this resolution captured.
    OtherDeclaration,
}

/// What the cache holds for one declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheEntryState {
    Fresh(Duration),
    /// Past its `cache` duration, or `marked` stale by `vars refresh`.
    Stale {
        age: Duration,
        marked: bool,
    },
    Absent,
    /// Only entries recorded for other resolutions, which count as absent.
    OtherDeclaration,
}

/// Whether `policy` captures over an entry in this state.
fn runs(policy: CachePolicy, entry: CacheEntryState) -> bool {
    match (policy, entry) {
        (CachePolicy::Never, _) | (CachePolicy::Auto, CacheEntryState::Fresh(_)) => false,
        (
            CachePolicy::Auto,
            CacheEntryState::Stale { .. }
            | CacheEntryState::Absent
            | CacheEntryState::OtherDeclaration,
        )
        | (CachePolicy::Force, _) => true,
    }
}

/// Return the cache entry's age, clamped to zero for future timestamps.
fn age_of(captured_at: Timestamp, now: Timestamp) -> Duration {
    Duration::try_from(now.duration_since(captured_at)).unwrap_or(Duration::ZERO)
}

/// Whether an entry is strictly inside its `cache` duration, so `0s` is never
/// fresh.
fn is_fresh(captured_at: Timestamp, cache: Option<FriendlyDuration>, now: Timestamp) -> bool {
    let limit = cache.map_or(DEFAULT_CACHE, FriendlyDuration::get);
    age_of(captured_at, now) < limit
}

/// What the run uses instead of the value it failed to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    Cached(Duration),
    Assumed,
}

/// The warning one failed capture prints.
fn warning(identity: &DynamicVarKey, error: &dyn fmt::Display, fallback: Fallback) -> String {
    match fallback {
        Fallback::Cached(age) => format!(
            "dynamic variable `{identity}` could not be refreshed: {error}; using the value {}",
            ago(age)
        ),
        Fallback::Assumed => {
            format!("dynamic variable `{identity}` {error}; assuming `false` for this run")
        }
    }
}

/// An age in its largest whole unit, truncated: `just now`, `45s`, `3h`, `2d`.
pub(crate) fn age(age: Duration) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let seconds = age.as_secs();
    if seconds < 1 {
        JUST_NOW.to_owned()
    } else if seconds < MINUTE {
        format!("{seconds}s")
    } else if seconds < HOUR {
        format!("{}m", seconds / MINUTE)
    } else if seconds < DAY {
        format!("{}h", seconds / HOUR)
    } else {
        format!("{}d", seconds / DAY)
    }
}

/// `cached 3h ago`, or `cached just now`.
fn ago(value: Duration) -> String {
    match age(value) {
        rendered if rendered == JUST_NOW => format!("cached {rendered}"),
        rendered => format!("cached {rendered} ago"),
    }
}

#[cfg(test)]
mod tests;
