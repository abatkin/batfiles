//! Location-root resolution.

use std::path::{Path, PathBuf};

use crate::env::Environment;
use crate::error::Error;
use crate::manifest::disabled::DisabledItems;
use crate::manifest::file;
use crate::vars::data::MachineData;
use crate::vars::dynamic::DynamicVarCache;
use crate::vars::machine::MachineVars;

/// The five location options, as parsed from the command line.
#[derive(Debug, Default)]
pub(crate) struct LocationInputs {
    pub batfiles_dir: Option<PathBuf>,
    pub home_dir: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
}

/// Config and cache roots for machine-local state.
#[derive(Debug)]
pub(crate) struct MachineRoots {
    /// The directory holding `vars.toml`, `data.toml`, and `disabled.toml`.
    pub config_dir: PathBuf,
    /// The directory holding the disposable `dynamic-vars.toml` cache.
    pub cache_dir: PathBuf,
}

/// Repository, destination home, config, and cache roots for repository commands.
#[derive(Debug)]
pub(crate) struct Roots {
    /// The destination home: the base for home-relative destinations.
    pub home: PathBuf,
    /// The leaf repository.
    pub batfiles_repo: PathBuf,
    /// Batfiles' own bookkeeping, which a repository command reads as well.
    pub machine: MachineRoots,
}

/// Every root a command that executes actions resolves: the repository roots and the state root.
#[derive(Debug)]
pub(crate) struct RunRoots {
    pub repository: Roots,
    /// The directory holding batfiles' record of `run` actions.
    pub state_dir: PathBuf,
}

impl MachineRoots {
    /// Path to machine-local `disabled.toml` under the config root.
    pub fn disabled_path(&self) -> PathBuf {
        self.config_dir.join(DisabledItems::FILE_NAME)
    }

    /// Path to machine-local `vars.toml` under the config root.
    pub fn machine_vars_path(&self) -> PathBuf {
        self.config_dir.join(MachineVars::FILE_NAME)
    }

    /// Path to machine-local `data.toml` under the config root.
    pub fn machine_data_path(&self) -> PathBuf {
        self.config_dir.join(MachineData::FILE_NAME)
    }

    /// Path to `dynamic-vars.toml` under the cache root.
    pub fn dynamic_vars_cache_path(&self) -> PathBuf {
        self.cache_dir.join(DynamicVarCache::FILE_NAME)
    }
}

impl Roots {
    /// The leaf repository's manifest file, which it must have.
    pub fn manifest_file(&self) -> Result<PathBuf, Error> {
        file::require(&self.batfiles_repo)
    }
}

/// Detect the invoking user's OS home.
pub(crate) fn detect_os_home() -> Result<PathBuf, Error> {
    std::env::home_dir().ok_or(Error::HomeUnavailable)
}

/// Select the working directory when it contains a manifest.
pub(crate) fn discover_working_repository() -> Result<Option<PathBuf>, Error> {
    let directory = std::env::current_dir().map_err(|source| Error::WorkingDirectory { source })?;
    Ok(file::find(&directory)?.map(|_| directory))
}

/// Resolve config and cache roots without repository discovery. Consult the OS home only if an
/// unresolved root needs its fallback.
pub(crate) fn resolve_machine_roots(
    cli: &LocationInputs,
    env: &Environment,
    os_home: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<MachineRoots, Error> {
    let config_dir = config_option(cli, env);
    let cache_dir = cache_option(cli, env);
    let os_home = if config_dir.is_none() || cache_dir.is_none() {
        Some(os_home()?)
    } else {
        None
    };
    Ok(machine_roots(config_dir, cache_dir, os_home.as_ref()))
}

/// Resolve the state root, which only commands that execute actions use. Consult the OS home
/// only if no option or variable selects it.
pub(crate) fn resolve_state_dir(
    cli: &LocationInputs,
    env: &Environment,
    os_home: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<PathBuf, Error> {
    match cli
        .state_dir
        .clone()
        .or_else(|| env.path_var("BATFILES_STATE_DIR"))
        .or_else(|| xdg_base(env, "XDG_STATE_HOME"))
    {
        Some(path) => Ok(path),
        // Like config and cache, the default uses the OS home, not the selected destination home.
        None => Ok(os_home()?.join(".local").join("state").join("batfiles")),
    }
}

/// Resolve the leaf repository alone, by the rules [`resolve_roots`] finds it by. Consult the OS
/// home only if nothing selects a repository or a destination home.
pub(crate) fn resolve_repository(
    cli: &LocationInputs,
    env: &Environment,
    working_repository: impl FnOnce() -> Result<Option<PathBuf>, Error>,
    os_home: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<PathBuf, Error> {
    if let Some(repository) = selected_repository(cli, env, working_repository)? {
        return Ok(repository);
    }
    let home = match home_option(cli, env) {
        Some(home) => home,
        None => os_home()?,
    };
    Ok(default_repository(&home))
}

/// Resolve every root, for a command that works from the leaf repository.
pub(crate) fn resolve_roots(
    cli: &LocationInputs,
    env: &Environment,
    working_repository: impl FnOnce() -> Result<Option<PathBuf>, Error>,
    os_home: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<Roots, Error> {
    let home = home_option(cli, env);
    let batfiles_repo = selected_repository(cli, env, working_repository)?;
    let config_dir = config_option(cli, env);
    let cache_dir = cache_option(cli, env);

    let os_home = if home.is_none() || config_dir.is_none() || cache_dir.is_none() {
        Some(os_home()?)
    } else {
        None
    };

    let home = home.unwrap_or_else(|| os_home.as_ref().expect(RESOLVED).clone());
    let batfiles_repo = batfiles_repo.unwrap_or_else(|| default_repository(&home));

    Ok(Roots {
        home,
        batfiles_repo,
        machine: machine_roots(config_dir, cache_dir, os_home.as_ref()),
    })
}

/// Assertion message for a missing home required by a fallback.
const RESOLVED: &str = "the OS home is resolved whenever a root needs it";

/// Fill unresolved config and cache roots from OS-home defaults. `os_home` must be `Some` if
/// either root is `None`.
fn machine_roots(
    config_dir: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
    os_home: Option<&PathBuf>,
) -> MachineRoots {
    // State defaults use the OS home, not the selected destination home.
    MachineRoots {
        config_dir: config_dir
            .unwrap_or_else(|| os_home.expect(RESOLVED).join(".config").join("batfiles")),
        cache_dir: cache_dir
            .unwrap_or_else(|| os_home.expect(RESOLVED).join(".cache").join("batfiles")),
    }
}

/// The destination home an invocation supplied directly, if any.
fn home_option(cli: &LocationInputs, env: &Environment) -> Option<PathBuf> {
    cli.home_dir
        .clone()
        .or_else(|| env.path_var("BATFILES_HOME"))
}

/// The leaf repository an invocation supplied directly, or else the one it runs in, if any.
fn selected_repository(
    cli: &LocationInputs,
    env: &Environment,
    working_repository: impl FnOnce() -> Result<Option<PathBuf>, Error>,
) -> Result<Option<PathBuf>, Error> {
    match cli
        .batfiles_dir
        .clone()
        .or_else(|| env.path_var("BATFILES_DIR"))
    {
        Some(path) => Ok(Some(path)),
        None => working_repository(),
    }
}

/// The leaf repository if nothing selects one, which follows the selected home.
fn default_repository(home: &Path) -> PathBuf {
    home.join("dotfiles")
}

/// The config root an invocation supplied directly, if any.
fn config_option(cli: &LocationInputs, env: &Environment) -> Option<PathBuf> {
    cli.config_dir
        .clone()
        .or_else(|| env.path_var("BATFILES_CONFIG_DIR"))
        .or_else(|| xdg_base(env, "XDG_CONFIG_HOME"))
}

/// The cache root an invocation supplied directly, if any.
fn cache_option(cli: &LocationInputs, env: &Environment) -> Option<PathBuf> {
    cli.cache_dir
        .clone()
        .or_else(|| env.path_var("BATFILES_CACHE_DIR"))
        .or_else(|| xdg_base(env, "XDG_CACHE_HOME"))
}

/// A batfiles directory rooted at an `$XDG_*` base, or `None` when the variable
/// is absent or empty. Whitespace is significant, as it is for the location
/// variables.
fn xdg_base(env: &Environment, key: &str) -> Option<PathBuf> {
    env.path_var(key).map(|base| base.join("batfiles"))
}

#[cfg(test)]
mod tests;
