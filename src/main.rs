use std::process::ExitCode;

use linenoise::cli;
use linenoise::error::{Error, Result};
use linenoise::wav;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ln: {}", error);
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.len() != 1 {
        return Err(Error::new("usage: ln <input>"));
    }

    let input = cli::resolve_input(&arguments[0])?;
    let source = std::fs::read_to_string(&input)
        .map_err(|e| Error::new(format!("cannot read '{}': {}", input.display(), e)))?;

    let render = linenoise::render(&source).map_err(|error| match error.line {
        Some(line) => Error::new(format!("{}:{}: {}", input.display(), line, error.message)),
        None => Error::new(format!("{}: {}", input.display(), error.message)),
    })?;

    let output = cli::output_path(&input);
    wav::write(&output, &render)
}
