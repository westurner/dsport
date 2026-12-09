//! `sphinxgrep` CLI entry point.

use std::process::ExitCode;

fn main() -> ExitCode {
    sphinxdocrs::grep::run_cli_from_env()
}
