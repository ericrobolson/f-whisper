use clap::{Parser, Subcommand};
use f_whisper::Config;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Local voice dictation. With no command, start the hotkey daemon."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// Toggle recording with this global shortcut.
    #[arg(long, default_value = if cfg!(target_os = "linux") { "Pause" } else { "F8" }, env = "F_WHISPER_HOTKEY")]
    pub hotkey: String,
    /// Show rolling previews, phrases after pauses, or only final text.
    #[arg(long, value_enum, default_value = "stream", env = "F_WHISPER_MODE")]
    pub mode: f_whisper::Mode,
    /// Replace the clipboard and paste final text using embedded Ctrl+V playback (Linux X11 only).
    #[arg(long = "type", global = true)]
    pub typing: bool,
    #[arg(
        long,
        global = true,
        env = "F_WHISPER_MODEL",
        default_value = "base.en"
    )]
    model: String,
    /// Use a local GGML file instead of a managed model.
    #[arg(long, global = true, env = "F_WHISPER_MODEL_PATH")]
    model_path: Option<PathBuf>,
    /// Use an existing whisper-server instead of building one.
    #[arg(long, global = true, env = "F_WHISPER_SERVER")]
    server_path: Option<PathBuf>,
    /// Installation directory (default ~/local-models).
    #[arg(long, global = true, env = "F_WHISPER_ROOT")]
    root: Option<PathBuf>,
    #[arg(long, global = true, env = "F_WHISPER_LANGUAGE", default_value = "en")]
    language: String,
}

#[derive(Subcommand)]
pub enum Command {
    /// Download and build missing assets, then exit.
    Install,
    /// Transcribe a WAV file once.
    Transcribe { file: PathBuf },
}

impl Cli {
    pub fn config(&self) -> Config {
        Config {
            root: self.root.clone(),
            model: self.model.clone(),
            model_path: self.model_path.clone(),
            server_path: self.server_path.clone(),
            language: self.language.clone(),
        }
    }
}
