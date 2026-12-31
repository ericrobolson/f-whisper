mod cli;
mod daemon;
mod keyboard;

use clap::Parser;
use cli::{Cli, Command};
use f_whisper::blocking::Client;
use std::process::ExitCode;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run() -> Result<()> {
    let cli = Cli::parse();
    let config = cli.config();
    eprintln!(
        "Preparing local whisper.cpp server and model (first launch may take several minutes)..."
    );
    match cli.command {
        Some(Command::Install) => {
            let (server, model) = f_whisper::install(&config)?;
            eprintln!("Server: {}\nModel: {}", server.display(), model.display());
        }
        Some(Command::Transcribe { file }) => {
            let wav = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let mut output = keyboard::Output::new(cli.typing)?;
            output.prepare()?;
            let client = Client::new(config)?;
            output.send(&client.transcribe_bytes(wav)?.text)?;
            if cli.typing {
                // Keep the X11 selection owner alive for the recipient to request the paste.
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
        None => daemon::run(config, &cli.hotkey, cli.typing, cli.mode)?,
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("f-whisper: {e}");
            ExitCode::FAILURE
        }
    }
}
