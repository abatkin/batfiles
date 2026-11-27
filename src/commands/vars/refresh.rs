//! `vars refresh`: mark entries of the dynamic-variable cache stale, so that the next
//! evaluation of their declarations captures again. See
//! [`docs/commands/vars.md`](../../../docs/commands/vars.md#vars-refresh).

use std::collections::BTreeSet;

use crate::commands::Session;
use crate::error::Error;
use crate::output::Reporter;
use crate::vars::dynamic::{CachedVar, DynamicVarCache, DynamicVarKey};

/// Mark the cache entries `keys` name stale, or every entry if `keys` is empty.
///
/// Reads only the machine cache, under the run lock, held from load through replacement. A
/// missing cache is empty and stays missing; a malformed one fails and is left alone. The cache
/// is rewritten once, only if a mark changed, and a failed write fails before anything is
/// reported. A key with no entry is reported, not refused.
pub(crate) fn run(keys: &[DynamicVarKey], session: &Session<'_>) -> Result<(), Error> {
    let (machine, _lock) = session.locked_machine_roots()?;
    let path = machine.dynamic_vars_cache_path();
    let mut cache = DynamicVarCache::load(&path)?;

    let named: BTreeSet<&DynamicVarKey> = keys.iter().collect();
    let mut changed = false;
    let mut mark = |entry: &mut CachedVar| {
        changed |= !entry.stale;
        entry.stale = true;
    };
    let outcome = if named.is_empty() {
        cache.entries.values_mut().for_each(&mut mark);
        Outcome::All(cache.entries.len())
    } else {
        Outcome::Named(
            named
                .into_iter()
                .map(|key| {
                    let entry = cache.entries.get_mut(&key.cache_key());
                    let matched = entry.is_some();
                    if let Some(entry) = entry {
                        mark(entry);
                    }
                    (key, matched)
                })
                .collect(),
        )
    };

    if changed {
        cache.save(&path)?;
    }
    outcome.report(session.reporter);
    Ok(())
}

/// What a refresh matched.
enum Outcome<'a> {
    /// Every entry: how many there were.
    All(usize),
    /// Each distinct key named, in key order, and whether it had an entry.
    Named(Vec<(&'a DynamicVarKey, bool)>),
}

impl Outcome<'_> {
    fn report(&self, reporter: &Reporter) {
        match self {
            Self::All(0) => reporter.info("nothing to refresh"),
            Self::All(1) => reporter.info("marked 1 dynamic variable stale"),
            Self::All(count) => reporter.info(&format!("marked {count} dynamic variables stale")),
            Self::Named(keys) => {
                for (key, matched) in keys {
                    if *matched {
                        reporter.info(&format!("marked `{key}` stale"));
                    } else {
                        reporter.info(&format!("nothing cached for `{key}`"));
                    }
                }
            }
        }
    }
}
