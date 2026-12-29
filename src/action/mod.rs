//! Dispatch prepared actions.

mod children;
mod copy;
mod create_dir;
pub(crate) mod edit_config;
mod fetch_archive;
mod fetch_file;
mod git_clone;
mod git_clone_list;
mod run;
mod symlink;
mod template;

use crate::error::Error;
use crate::filesystem::install::SeedOutcome;
use crate::manifest::actions::Action;
use crate::manifest::file::ManifestFormat;
use crate::manifest::item::ItemId;
use crate::manifest::remote::Tree;
use crate::manifest::template::Resolver;
use crate::run::clone_list::PreparedList;
use crate::run::context::RunContext;

/// Inputs for executing an action.
///
/// Clone lists require prepared entries. Other executable actions use `Declared`; inclusions
/// must be expanded before dispatch.
pub(crate) enum PreparedAction<'a> {
    /// An action that needs only its manifest declaration.
    Declared(&'a Action),
    /// A clone list, read for this run.
    CloneList(PreparedList<'a>),
}

/// What a dispatched action did.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Applied {
    /// Whether it changed something: it installed, replaced, or edited a node, created its directory,
    /// cloned or moved a checkout, or ran its command successfully.
    pub changed: bool,
    /// Whether an action with a trigger did all of its work: its command succeeded, or each of its
    /// destinations was installed or compared and found to match.
    pub succeeded: bool,
}

/// For an action whose success is a change, or which has no trigger to satisfy.
impl From<bool> for Applied {
    fn from(changed: bool) -> Self {
        Self {
            changed,
            succeeded: changed,
        }
    }
}

impl From<SeedOutcome> for Applied {
    fn from(outcome: SeedOutcome) -> Self {
        Self {
            changed: outcome == SeedOutcome::Installed,
            succeeded: outcome != SeedOutcome::Kept,
        }
    }
}

/// Execute a prepared action, whose trigger, if it has one, has fired.
///
/// `declared_in` is the format of the manifest that declares it, and `tree` the tree it came from. Symlink, copy, and template actions resolve sources
/// against it, and a `run` action's command runs in its root; clone lists are already prepared. Each
/// action resolves its template fields with `fields` once, before it does anything else.
pub(crate) fn dispatch(
    prepared: &PreparedAction<'_>,
    declared_in: ManifestFormat,
    tree: Tree<&ItemId>,
    fields: &Resolver<'_, '_>,
    context: &RunContext,
) -> Result<Applied, Error> {
    let action = match prepared {
        PreparedAction::CloneList(list) => {
            return git_clone_list::git_clone_list(list, fields, context).map(Applied::from);
        }
        PreparedAction::Declared(action) => action,
    };
    match action {
        Action::Symlink(action) => symlink::link(action, tree, fields, context).map(Applied::from),
        Action::SymlinkDir(action) => {
            symlink::link_dir(action, tree, fields, context).map(Applied::from)
        }
        Action::CreateDir(action) => {
            create_dir::create_dir(action, fields, context).map(Applied::from)
        }
        Action::Copy(action) => copy::copy(action, tree, fields, context).map(Applied::from),
        Action::CopyDir(action) => copy::copy_dir(action, tree, fields, context),
        Action::Template(action) => {
            template::template(action, tree, fields, context).map(Applied::from)
        }
        Action::EditConfig(action) => {
            edit_config::edit_config(action, declared_in, fields, context).map(Applied::from)
        }
        Action::FetchFile(action) => {
            fetch_file::fetch_file(action, fields, context).map(Applied::from)
        }
        Action::FetchArchive(action) => {
            fetch_archive::fetch_archive(action, fields, context).map(Applied::from)
        }
        Action::GitClone(action) => {
            git_clone::git_clone(action, fields, context).map(Applied::from)
        }
        Action::Run(action) => run::run(action, tree, fields, context).map(Applied::from),
        Action::IncludeRemote(_) => {
            unreachable!("an inclusion is expanded during assembly and never dispatched")
        }
        Action::GitCloneList(_) => {
            unreachable!("an executable clone list is prepared before any action runs")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Environment;
    use crate::filesystem::mode::RunMode;
    use crate::location::{MachineRoots, Roots};
    use crate::manifest::condition::{Bindings, HostNamespaces};
    use crate::manifest::template::EnvAccess;
    use crate::output::Reporter;
    use crate::run::context::DestinationOptions;
    use crate::vars::scope::VarScope;

    /// Dispatch `declaration` as `Declared`, bypassing preparation to exercise
    /// the dispatch boundary's invariants.
    fn dispatch_declared(declaration: &str) {
        let tree = tempfile::tempdir().expect("a temporary root");
        let roots = Roots {
            home: tree.path().join("home"),
            batfiles_repo: tree.path().to_path_buf(),
            machine: MachineRoots {
                config_dir: tree.path().join("config"),
                cache_dir: tree.path().join("cache"),
            },
        };
        let reporter = Reporter::new(false);
        let context = RunContext::new(
            &roots,
            RunMode::Perform,
            Default::default(),
            DestinationOptions::default(),
            &reporter,
        )
        .expect("the roots resolve");
        let action = crate::manifest::read_record(declaration).expect("the declaration parses");

        let scope = VarScope::empty();
        let host =
            HostNamespaces::capture(&Environment::from_pairs(std::iter::empty::<(&str, &str)>()));
        let bindings = Bindings::new(&scope, &host);
        let fields = Resolver::new("the record", &bindings, EnvAccess::Allowed);

        let _ = dispatch(
            &PreparedAction::Declared(&action),
            ManifestFormat::Toml,
            Tree::Leaf,
            &fields,
            &context,
        );
    }

    #[test]
    #[should_panic(expected = "an executable clone list is prepared before any action runs")]
    fn dispatch_refuses_an_unprepared_clone_list() {
        dispatch_declared(
            r#"type = "git-clone-list"
source = "plugins.txt"
dest-dir = "~/.plugins"
"#,
        );
    }

    #[test]
    #[should_panic(expected = "an inclusion is expanded during assembly and never dispatched")]
    fn dispatch_refuses_an_inclusion() {
        dispatch_declared(
            r#"type = "include-remote"
remote = "corporate"
"#,
        );
    }
}
