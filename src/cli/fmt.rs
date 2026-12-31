//! `fmt`, which formats the leaf repository's manifest and executes nothing in it. It takes no
//! shared option group.

use std::num::NonZeroUsize;

use clap::Args;

/// The columns a line is wrapped to unless `--width` says otherwise.
const DEFAULT_WIDTH: NonZeroUsize = NonZeroUsize::new(120).expect("a positive width");

#[derive(Debug, Args)]
pub(crate) struct FmtArgs {
    /// Wrap lines to this many columns where they can be
    #[arg(long, value_name = "COLUMNS", default_value_t = DEFAULT_WIDTH)]
    pub width: NonZeroUsize,

    /// Write nothing, and fail if formatting would change the file
    #[arg(long)]
    pub check: bool,

    /// Write nothing, and report whether formatting would change the file
    #[arg(long)]
    pub dry_run: bool,
}

#[cfg(test)]
mod tests {
    use crate::cli::Command;
    use crate::cli::testing::{error_kind, parse};
    use clap::error::ErrorKind;

    #[test]
    fn the_width_is_a_positive_integer_and_120_by_default() {
        for (args, expected) in [
            (&["batfiles", "fmt"][..], 120),
            (&["batfiles", "fmt", "--width", "80"], 80),
        ] {
            let Command::Fmt(args) = parse(args).command else {
                panic!("expected fmt");
            };
            assert_eq!(args.width.get(), expected);
        }
        for width in ["0", "wide", "-1", "80.5", ""] {
            let width = format!("--width={width}");
            assert_eq!(
                error_kind(&["batfiles", "fmt", &width]),
                ErrorKind::ValueValidation,
                "{width}"
            );
        }
    }

    #[test]
    fn check_and_dry_run_go_together() {
        let Command::Fmt(args) = parse(&["batfiles", "fmt", "--check", "--dry-run"]).command else {
            panic!("expected fmt");
        };
        assert!(args.check && args.dry_run);
    }
}
