//! Local whisper.cpp dictation for Linux and macOS.
//!
//! Enable `sync` for `blocking::Client`, or `async` for the Tokio-based `Client`.
//! Each client owns one server. Construction installs missing assets and waits for
//! the model, without opening the microphone. Only the CLI registers hotkeys.
//!
//! Disable default features to omit the CLI when embedding this crate.
mod config;
pub use config::Config;
#[cfg(feature = "runtime")]
mod install;
#[cfg(feature = "runtime")]
pub use install::install;
#[cfg(feature = "sync")]
pub mod blocking;
#[cfg(feature = "async")]
mod client;
#[cfg(any(feature = "async", feature = "sync"))]
mod recorder;
#[cfg(any(feature = "async", feature = "sync"))]
mod server;
#[cfg(feature = "async")]
pub use client::Client;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "runtime", derive(serde::Deserialize))]
pub struct Transcript {
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("installation failed: {0}")]
    Install(String),
    #[error("whisper-server: {0}")]
    Server(String),
    #[error("microphone: {0}")]
    Audio(String),
    #[error("already recording")]
    AlreadyRecording,
    #[error("not recording")]
    NotRecording,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[cfg(feature = "runtime")]
    #[error("inference failed: {0}")]
    Http(#[from] reqwest::Error),
    #[cfg(feature = "async")]
    #[error(transparent)]
    Worker(#[from] tokio::task::JoinError),
}

#[cfg(any(feature = "sync", feature = "async"))]
mod live;

/// Controls preview delivery. Stopping always transcribes the complete recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "cli", derive(clap::ValueEnum))]
pub enum Mode {
    #[default]
    Final,
    Stream,
    Sentence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptEvent {
    /// Replace the live preview with the latest five-second window.
    Partial(String),
    /// Newly stable words or a phrase followed by a pause.
    Committed(String),
    /// Complete transcript, superseding all preview events.
    Final(String),
    /// A preview could not be generated. Recording continues.
    PreviewError(String),
}
