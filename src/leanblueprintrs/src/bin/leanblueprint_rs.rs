use clap::Parser;
use leanblueprintrs::cli::{Cli, run_cli};

fn main() {
    let cli = Cli::parse();
    match run_cli(cli) {
        Ok(msg) => {
            if !msg.is_empty() {
                println!("{msg}");
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}
