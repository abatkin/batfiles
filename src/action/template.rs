//! `template`: seed a destination with a text file rendered from a repository template.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use super::copy::metadata_of_source;
use crate::error::Error;
use crate::filesystem::install::{self, SeedOutcome};
use crate::manifest::actions::TemplateAction;
use crate::manifest::check::ValueRule;
use crate::manifest::file_mode::FileMode;
use crate::manifest::item::ItemId;
use crate::manifest::remote::Tree;
use crate::manifest::template::Resolver;
use crate::manifest::template::file::FileTemplate;
use crate::output::Verb;
use crate::run::context::RunContext;

/// Carry out one `template` action. The source must be a readable regular file even where the
/// destination is kept, but its text is read, parsed, and rendered only where it is needed.
pub(super) fn template(
    action: &TemplateAction,
    tree: Tree<&ItemId>,
    fields: &Resolver<'_, '_>,
    context: &RunContext,
) -> Result<SeedOutcome, Error> {
    let dest = context.destination(&fields.field("dest", &action.dest, ValueRule::Destination)?);
    let source = context.source(tree, &action.source)?;
    let file = open(&source)?;
    install::seed_text(
        install::SeedDescription {
            verb: Verb::Render,
            origin: source.display().to_string(),
            source: Some(&source),
        },
        &dest,
        action.mode.map(FileMode::bits),
        &context.seeding(&action.trigger),
        || fields.file(&FileTemplate::parse(&source, &read(file, &source)?)?),
    )
}

/// Open a source the manifest named, following a final symlink. Only a regular file is opened:
/// opening a FIFO would wait for a writer.
fn open(source: &Path) -> Result<File, Error> {
    if !metadata_of_source(source)?.is_file() {
        return Err(Error::TemplateNotAFile {
            path: source.to_path_buf(),
        });
    }
    File::open(source).map_err(Error::reading(source))
}

/// The whole text of `file`, opened at `source`.
fn read(mut file: File, source: &Path) -> Result<String, Error> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(Error::reading(source))?;
    // The bytes are left out of the error, which would show them in debug output.
    String::from_utf8(bytes).map_err(|error| Error::TemplateNotText {
        path: source.to_path_buf(),
        offset: error.utf8_error().valid_up_to(),
    })
}
