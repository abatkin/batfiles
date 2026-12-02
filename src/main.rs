//! The `batfiles` binary.

mod action;
mod app;
mod cli;
mod commands;
mod env;
mod error;
mod filesystem;
mod location;
mod manifest;
mod output;
mod release;
mod run;
mod source;
mod subprocess;
mod vars;
mod version;

use std::process::ExitCode;
use std::thread;

/// The stack the command runs on: enough for variables nested as deeply as the
/// [safeguard](vars::scope::MAX_DEPTH) allows, in any build, whatever stack the platform gives a
/// main thread (1 MiB on Windows). Reading a variable evaluates it inside the evaluation that
/// read it, so each nested variable takes another evaluator's fixed share of the stack; the
/// depth of an expression takes none. It is reserved, not committed, so only what an evaluation
/// uses is ever touched.
const STACK_SIZE: usize = 128 * 1024 * 1024;

/// Run the command on a thread with a [`STACK_SIZE`] stack, or on the main thread if none can be
/// started. A panic in the command panics the process.
fn main() -> ExitCode {
    match thread::Builder::new()
        .name("main".to_owned())
        .stack_size(STACK_SIZE)
        .spawn(app::run)
    {
        Ok(command) => command
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(_) => app::run(),
    }
}
