use std::process::ExitCode;

use linenoise::error::Result;
use linenoise::playback::CpalPlayer;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lnc: {}", error);
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    linenoise::app::run(&arguments, &CpalPlayer)
}
