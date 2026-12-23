mod record;
mod requests;
mod response;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Exit code for usage and file errors. 1 and 2 are reserved for verdicts.
const ERROR: u8 = 3;

/// Checks whether a change to your LLM serving setup made responses worse.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Send every request to a server and save the responses
    Record(record::Args),
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let _ = error.print();
            // --help and --version also arrive here.
            return ExitCode::from(if error.use_stderr() { ERROR } else { 0 });
        }
    };
    let Command::Record(args) = cli.command;
    match record::run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(ERROR)
        }
    }
}
