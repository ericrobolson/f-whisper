use crate::{
    Error, Mode, Result, TranscriptEvent,
    live::{self, Agreement, Listener, Live, Phrases},
};
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::time::{Duration, Instant};
use std::{
    io::Cursor,
    sync::{Arc, Mutex, mpsc},
    thread,
};

#[derive(Default)]
struct Audio {
    mono: Vec<f32>,
    failure: Option<String>,
}

impl Audio {
    fn push<T: SizedSample>(&mut self, input: &[T], channels: usize)
    where
        f32: FromSample<T>,
    {
        self.mono.extend(input.chunks_exact(channels).map(|frame| {
            frame.iter().map(|v| v.to_sample::<f32>()).sum::<f32>() / channels as f32
        }));
    }

    fn wav(&self, rate: u32) -> Result<Vec<u8>> {
        if let Some(e) = &self.failure {
            return Err(Error::Audio(e.clone()));
        }
        if self.mono.is_empty() {
            return Err(Error::Audio("no audio captured".into()));
        }
        let mut out = Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(
            &mut out,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(audio_error)?;
        // Integrate each source frame over its overlap with the output frames.
        let mut remaining = rate;
        let mut sum = 0.;
        for sample in &self.mono {
            let mut width = 16000;
            while width > 0 {
                let n = remaining.min(width);
                sum += sample * n as f32;
                remaining -= n;
                width -= n;
                if remaining == 0 {
                    writer
                        .write_sample((sum / rate as f32 * 32768.) as i16)
                        .map_err(audio_error)?;
                    sum = 0.;
                    remaining = rate;
                }
            }
        }
        writer.finalize().map_err(audio_error)?;
        Ok(out.into_inner())
    }
}

fn audio_error(e: impl ToString) -> Error {
    Error::Audio(e.to_string())
}

fn previews(live: Live, data: Arc<Mutex<Audio>>, rate: u32, stop: mpsc::Receiver<()>) {
    let http = match live.http() {
        Ok(http) => http,
        Err(e) => {
            (live.emit)(TranscriptEvent::PreviewError(e.to_string()));
            return;
        }
    };
    let mut agreement = Agreement::default();
    let mut phrases = Phrases::default();
    let mut last = 0;
    let interval = Duration::from_millis(if live.mode == Mode::Stream { 500 } else { 100 });
    let mut delay = interval;
    while let Err(mpsc::RecvTimeoutError::Timeout) = stop.recv_timeout(delay) {
        let now = Instant::now();
        delay = interval;
        let (start, chunk) = {
            let buf = data.lock().unwrap();
            let len = buf.mono.len();
            let range = if live.mode == Mode::Stream {
                if len == last {
                    continue;
                }
                last = len;
                len.saturating_sub(rate as usize * 5)..len
            } else {
                let Some(range) = phrases.next(&buf.mono, rate as usize) else {
                    continue;
                };
                range
            };
            (
                range.start,
                Audio {
                    mono: buf.mono[range].to_vec(),
                    failure: None,
                },
            )
        };
        // Only one preview can be in flight. Never hold the audio lock during HTTP.
        let result = chunk.wav(rate).and_then(|wav| live::infer(&http, wav));
        if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            break;
        }
        match result {
            Ok(t) if live.mode == Mode::Stream => agreement.update(start, &t.text, &live.emit),
            Ok(t) if !t.text.trim().is_empty() => {
                (live.emit)(TranscriptEvent::Committed(t.text.trim().to_owned()))
            }
            Ok(_) => {}
            Err(e) => (live.emit)(TranscriptEvent::PreviewError(e.to_string())),
        }
        delay = interval.saturating_sub(now.elapsed());
    }
}

// CoreAudio streams must stay on the thread that owns them. A dropped
// handle always closes the microphone, even if a request was cancelled.
pub struct Recorder {
    emit: Option<Listener>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<Result<Captured>>>,
}

type Captured = (Arc<Mutex<Audio>>, u32);

impl Recorder {
    pub fn start(live: Option<Live>) -> Result<Self> {
        let emit = live.as_ref().map(|l| l.emit.clone());
        let (ready, started) = mpsc::sync_channel(0);
        let (stop, until_stop) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("f-whisper-input".into())
            .spawn(move || {
                let capture = Capture::start()?;
                let (end, stop_preview) = mpsc::channel();
                let preview = if let Some(live) = live.filter(|l| l.mode != Mode::Final) {
                    let data = capture.data.clone();
                    let rate = capture.rate;
                    Some(
                        thread::Builder::new()
                            .name("f-whisper-preview".into())
                            .spawn(move || previews(live, data, rate, stop_preview))?,
                    )
                } else {
                    None
                };
                let _ = ready.send(());
                let _ = until_stop.recv();
                let _ = end.send(());
                drop(capture.stream);
                if let Some(handle) = preview {
                    handle
                        .join()
                        .map_err(|_| audio_error("preview thread failed"))?;
                }
                Ok((capture.data, capture.rate))
            })?;
        let mut recorder = Self {
            emit,
            stop,
            worker: Some(worker),
        };
        if started.recv().is_err() {
            recorder.close()?;
            return Err(audio_error("capture stopped before startup"));
        }
        Ok(recorder)
    }

    fn close(&mut self) -> Result<Captured> {
        let _ = self.stop.send(());
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| audio_error("capture thread failed"))?
    }

    pub fn finish(mut self) -> Result<(Vec<u8>, Option<Listener>)> {
        let (data, rate) = self.close()?;
        Ok((data.lock().unwrap().wav(rate)?, self.emit.take()))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.close();
        }
    }
}

struct Capture {
    stream: cpal::Stream,
    data: Arc<Mutex<Audio>>,
    rate: u32,
}

impl Capture {
    fn start() -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| audio_error("no default input device"))?;
        let config = device.default_input_config().map_err(audio_error)?;
        match config.sample_format() {
            SampleFormat::I16 => Self::open::<i16>(device, config.into()),
            SampleFormat::U16 => Self::open::<u16>(device, config.into()),
            SampleFormat::I24 => Self::open::<cpal::I24>(device, config.into()),
            SampleFormat::I32 => Self::open::<i32>(device, config.into()),
            SampleFormat::F32 => Self::open::<f32>(device, config.into()),
            SampleFormat::F64 => Self::open::<f64>(device, config.into()),
            f => Err(audio_error(format!("unsupported sample format {f}"))),
        }
    }

    fn open<T: SizedSample>(device: cpal::Device, config: cpal::StreamConfig) -> Result<Self>
    where
        f32: FromSample<T>,
    {
        let data = Arc::new(Mutex::new(Audio::default()));
        let samples = data.clone();
        let errors = data.clone();
        let channels = config.channels as usize;
        let stream = device
            .build_input_stream(
                &config,
                move |input: &[T], _| samples.lock().unwrap().push(input, channels),
                move |e| errors.lock().unwrap().failure = Some(e.to_string()),
                None,
            )
            .map_err(audio_error)?;
        stream.play().map_err(audio_error)?;
        Ok(Self {
            stream,
            data,
            rate: config.sample_rate.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_to_mono() {
        for rate in [8000, 16000, 44100, 48000] {
            let mut data = Audio::default();
            assert!(data.wav(rate).is_err());
            data.push(&[0i16, 16384].repeat(rate as usize), 2);
            let mut reader = hound::WavReader::new(Cursor::new(data.wav(rate).unwrap())).unwrap();
            assert_eq!(reader.spec().sample_rate, 16000);
            assert_eq!(reader.spec().channels, 1);
            assert_eq!(reader.duration(), 16000);
            assert!(reader.samples::<i16>().all(|s| s.unwrap() == 8192));
        }
    }
}
