mod checks;
mod compare;
mod interval;
mod record;
mod report;
mod requests;
mod response;

use std::io::Write;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use interval::Verdict;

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
    /// Compare recordings: exits with 0 for PASS, 1 for FAIL, 2 for INCONCLUSIVE
    Compare(compare::Args),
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
    let result = match cli.command {
        Command::Record(args) => record::run(args).await.map(|()| 0),
        Command::Compare(args) => compare(args),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            // Messages can quote file contents, which include model output.
            eprintln!("error: {}", report::clean(&message));
            ExitCode::from(ERROR)
        }
    }
}

fn compare(args: compare::Args) -> Result<u8, String> {
    let (verdict, text) = compare::run(args)?;
    std::io::stdout()
        .write_all(text.as_bytes())
        .map_err(|e| format!("cannot print the report: {e}"))?;
    Ok(match verdict {
        Verdict::Pass => 0,
        Verdict::Fail => 1,
        Verdict::Inconclusive => 2,
    })
}
