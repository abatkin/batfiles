//! Execute a validated clone list in order, warning on recoverable entry failures.

use crate::error::Error;
use crate::manifest::check::ValueRule;
use crate::manifest::template::Resolver;
use crate::output::escape_controls;
use crate::run::clone_list::PreparedList;
use crate::run::context::RunContext;
use crate::run::selection::Disposition;
use crate::source::git::{self, GitError};

/// Create the destination directory and process entries in list order. `list`
/// was read during preparation; an empty one declares no repositories. Entries
/// the command did not request are passed over without a word. Return whether an entry was
/// cloned or its checkout moved.
pub(super) fn git_clone_list(
    list: &PreparedList<'_>,
    fields: &Resolver<'_, '_>,
    context: &RunContext,
) -> Result<bool, Error> {
    let dest_dir = fields.field("dest-dir", list.dest_dir(), ValueRule::Destination)?;
    let dest_dir = context.destination(&dest_dir);
    if !context.ensure_directory(&dest_dir)?.usable() {
        return Ok(false);
    }
    let mut changed = false;

    let name = list.name();

    if list.is_empty() {
        context.reporter().detail(
            1,
            &format!("no repositories to clone in {}", escape_controls(&name)),
        );
    }
    for entry in list.entries() {
        let declared = &entry.declared;
        let not_cloning = || {
            escape_controls(&format!(
                "not cloning {} ({})",
                declared.repository,
                declared.written_at(&name)
            ))
        };
        match &entry.disposition {
            Disposition::Allowed => {}
            Disposition::NotRequested => continue,
            Disposition::AllowedInPart => {
                unreachable!("an entry holds nothing to reach into, so it is never allowed in part")
            }
            Disposition::Excluded(exclusion) => {
                let line = format!("{}: {}", not_cloning(), exclusion.reason());
                exclusion.report(context.reporter(), &line);
                continue;
            }
        }

        let dest = dest_dir.join(&declared.dest_name);
        match git::clone_or_update(
            &declared.repository,
            &dest,
            declared.git_ref.as_deref(),
            context.repository(),
            &context.conflict_resolver(),
        ) {
            Ok(moved) => changed |= moved,
            Err(failure) if is_recoverable_entry_error(&failure) => context
                .reporter()
                .warn(&format!("{}: {failure}", not_cloning())),
            Err(failure) => return Err(failure),
        }
    }
    Ok(changed)
}

/// Return whether an entry failure allows processing to continue. Git launch and filesystem
/// failures stop the run.
fn is_recoverable_entry_error(error: &Error) -> bool {
    match error {
        Error::DestinationExists { .. } => true,
        // Preserve the original failure's recoverability even if restoring the old node failed.
        Error::SetAside { source, .. } => is_recoverable_entry_error(source),
        Error::Git(failure) => match failure {
            GitError::Failed { .. }
            | GitError::NotAClone { .. }
            | GitError::CloneElsewhere { .. }
            | GitError::CloneIncomplete { .. }
            | GitError::RefUnresolvable { .. } => true,
            // A Git launch failure also prevents later entries from running.
            GitError::Unavailable { .. } => false,
        },
        _ => false,
    }
}
