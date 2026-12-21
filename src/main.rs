use std::process::ExitCode;

use linenoise::error::Result;
use linenoise::playback::CpalPlayer;
use linenoise::progress::TerminalProgressUi;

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
    let shutdown = linenoise::watch::SignalShutdown::install()?;
    linenoise::app::run_with_io(
        &arguments,
        &CpalPlayer,
        &TerminalProgressUi::stderr(),
        &shutdown,
    )
}
