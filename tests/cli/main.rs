//! End-to-end tests of the built `batfiles` binary, grouped by behavior with shared fixtures in
//! `support`.

mod support;

mod action_triggers;
mod apply;
mod bootstrap;
mod clone;
mod clone_list_addresses;
mod clone_lists;
mod conditions;
mod create_dir_and_copy;
mod data;
mod decompressing;
mod disabled;
mod documentation;
mod edit_config;
mod fetch_actions;
mod fmt;
mod git_clone_action;
mod git_remotes;
mod groups;
mod https;
mod inclusion;
mod inclusion_addresses;
mod inclusion_clone_lists;
mod inclusion_data;
mod inclusion_filters;
mod inclusion_vars;
mod init;
mod locations;
mod manifest;
mod manifest_errors;
mod manifest_file;
mod manifest_writing;
mod reference_pages;
mod refresh_content;
mod run_launch;
mod run_lock;
mod selection;
mod surface;
mod template_action;
mod templates;
mod unzipping;
mod update;
mod var_templates;
mod vars;
mod vars_eval;

#[cfg(unix)]
mod conflicts;
#[cfg(unix)]
mod dry_run;
#[cfg(unix)]
mod dynamic_templates;
#[cfg(unix)]
mod dynamic_vars;
#[cfg(unix)]
mod file_and_archive_remotes;
// Symlink actions, which are Unix-only.
#[cfg(unix)]
mod inclusion_composition;
#[cfg(unix)]
mod linking;
#[cfg(unix)]
mod release_remotes;
#[cfg(unix)]
mod remote_origins;
// Commands run through `sh`.
#[cfg(unix)]
mod run_action;
#[cfg(unix)]
mod var_cases;
#[cfg(unix)]
mod vars_refresh;
