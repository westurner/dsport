//! `sg` short-alias CLI entry point for `sphinxgrep`.

use std::process::ExitCode;

fn main() -> ExitCode {
    sphinxdocrs::grep::run_cli_from_env()
}
