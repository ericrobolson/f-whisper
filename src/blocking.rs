//! Synchronous dictation client.
use crate::{
    Config, Error, Result, Transcript,
    recorder::Recorder,
    server::{Server, TIMEOUT},
};
use reqwest::blocking::Client as Http;
use std::path::Path;

pub struct Client {
    recording: Option<Recorder>,
    http: Http,
    server: Server,
}

impl Client {
    /// Prepare the server without opening the microphone.
    pub fn new(config: Config) -> Result<Self> {
        let server = Server::start(config)?;
        let http = server.http(TIMEOUT)?;
        Ok(Self {
            server,
            http,
            recording: None,
        })
    }

    /// Whether this client currently holds the microphone.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Open the default input device without live previews.
    pub fn start_recording(&mut self) -> Result<()> {
        self.start(None)
    }

    /// Start microphone capture with live events. Keep the callback short and
    /// non-blocking. Final is delivered before stop_recording returns successfully.
    pub fn start_recording_with_events(
        &mut self,
        mode: crate::Mode,
        emit: impl Fn(crate::TranscriptEvent) + Send + Sync + 'static,
    ) -> Result<()> {
        self.start(Some(crate::live::Live {
            socket: self.server.socket.clone(),
            mode,
            emit: std::sync::Arc::new(emit),
        }))
    }

    fn start(&mut self, live: Option<crate::live::Live>) -> Result<()> {
        if self.is_recording() {
            return Err(Error::AlreadyRecording);
        }
        self.recording = Some(Recorder::start(live)?);
        Ok(())
    }

    /// Stop capture and discard audio without a final event.
    pub fn cancel_recording(&mut self) -> Result<()> {
        self.recording.take().ok_or(Error::NotRecording)?;
        Ok(())
    }

    /// Close the microphone and transcribe the entire recording.
    pub fn stop_recording(&mut self) -> Result<Transcript> {
        let recording = self.recording.take().ok_or(Error::NotRecording)?;
        let (wav, emit) = recording.finish()?;
        let transcript = self.transcribe_bytes(wav)?;
        if let Some(emit) = emit {
            emit(crate::TranscriptEvent::Final(transcript.text.clone()));
        }
        Ok(transcript)
    }

    /// Read a local WAV file and return its transcript.
    pub fn transcribe_file(&self, path: impl AsRef<Path>) -> Result<Transcript> {
        self.transcribe_bytes(std::fs::read(path)?)
    }

    /// Submit a complete WAV file including its header.
    pub fn transcribe_bytes(&self, wav: impl Into<Vec<u8>>) -> Result<Transcript> {
        crate::live::infer(&self.http, wav.into())
    }

    /// Stop capture and reap the server process.
    pub fn shutdown(mut self) -> Result<()> {
        self.recording.take();
        self.server.stop()
    }
}
