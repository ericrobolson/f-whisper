//! Asynchronous dictation client.
use crate::{
    Config, Error, Result, Transcript,
    recorder::Recorder,
    server::{INFERENCE, Server, TIMEOUT},
};
use reqwest::{
    Client as Http,
    multipart::{Form, Part},
};
use std::path::Path;

pub struct Client {
    recording: Option<Recorder>,
    http: Http,
    server: Server,
}

impl Client {
    /// Prepare the server without opening the microphone.
    pub async fn new(config: Config) -> Result<Self> {
        let server = tokio::task::spawn_blocking(move || Server::start(config)).await??;
        let http = Http::builder()
            .no_proxy()
            .unix_socket(server.socket.clone())
            .timeout(TIMEOUT)
            .build()?;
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
    pub async fn start_recording(&mut self) -> Result<()> {
        self.start(None).await
    }

    /// Start microphone capture with live events. Keep the callback short and
    /// non-blocking. Final is delivered before stop_recording returns successfully.
    pub async fn start_recording_with_events(
        &mut self,
        mode: crate::Mode,
        emit: impl Fn(crate::TranscriptEvent) + Send + Sync + 'static,
    ) -> Result<()> {
        self.start(Some(crate::live::Live {
            socket: self.server.socket.clone(),
            mode,
            emit: std::sync::Arc::new(emit),
        }))
        .await
    }

    async fn start(&mut self, live: Option<crate::live::Live>) -> Result<()> {
        if self.is_recording() {
            return Err(Error::AlreadyRecording);
        }
        self.recording = Some(tokio::task::spawn_blocking(move || Recorder::start(live)).await??);
        Ok(())
    }

    /// Stop capture and discard audio without a final event.
    pub async fn cancel_recording(&mut self) -> Result<()> {
        let recording = self.recording.take().ok_or(Error::NotRecording)?;
        tokio::task::spawn_blocking(move || drop(recording)).await?;
        Ok(())
    }

    /// Close the microphone and transcribe the entire recording.
    pub async fn stop_recording(&mut self) -> Result<Transcript> {
        let recording = self.recording.take().ok_or(Error::NotRecording)?;
        let (wav, emit) = tokio::task::spawn_blocking(move || recording.finish()).await??;
        let transcript = self.transcribe_bytes(wav).await?;
        if let Some(emit) = emit {
            emit(crate::TranscriptEvent::Final(transcript.text.clone()));
        }
        Ok(transcript)
    }

    /// Read a local WAV file and return its transcript.
    pub async fn transcribe_file(&self, path: impl AsRef<Path>) -> Result<Transcript> {
        self.transcribe_bytes(tokio::fs::read(path).await?).await
    }

    /// Submit a complete WAV file including its header.
    pub async fn transcribe_bytes(&self, wav: impl Into<Vec<u8>>) -> Result<Transcript> {
        let file = Part::bytes(wav.into())
            .file_name("recording.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .part("file", file)
            .text("response_format", "json");
        let response = self
            .http
            .post(INFERENCE)
            .multipart(form)
            .send()
            .await?
            .error_for_status()?;
        Ok(response.json().await?)
    }

    /// Stop capture and reap the server process.
    pub async fn shutdown(mut self) -> Result<()> {
        tokio::task::spawn_blocking(move || {
            self.recording.take();
            self.server.stop()
        })
        .await?
    }
}
