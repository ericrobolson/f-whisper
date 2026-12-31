use crate::{Mode, Result, Transcript, TranscriptEvent as Event, server::INFERENCE};
use reqwest::blocking::{
    Client,
    multipart::{Form, Part},
};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(crate) type Listener = Arc<dyn Fn(Event) + Send + Sync>;
pub(crate) struct Live {
    pub socket: PathBuf,
    pub mode: Mode,
    pub emit: Listener,
}

pub(crate) fn infer(http: &Client, wav: Vec<u8>) -> Result<Transcript> {
    let file = Part::bytes(wav)
        .file_name("recording.wav")
        .mime_str("audio/wav")?;
    let form = Form::new()
        .part("file", file)
        .text("response_format", "json");
    Ok(http
        .post(INFERENCE)
        .multipart(form)
        .send()?
        .error_for_status()?
        .json()?)
}

impl Live {
    pub fn http(&self) -> Result<Client> {
        Ok(Client::builder()
            .no_proxy()
            .unix_socket(self.socket.clone())
            .timeout(Duration::from_secs(10))
            .build()?)
    }
}

/// Match the previous window's suffix to the new window's prefix when audio
/// rolls off the left edge. Only commit words shared by consecutive decodes.
#[derive(Default)]
pub(crate) struct Agreement {
    previous: Vec<String>,
    committed: usize,
    start: usize,
}

fn normalized(word: &str) -> String {
    word.trim_matches(|c: char| c.is_ascii_punctuation())
        .to_lowercase()
}

impl Agreement {
    pub fn update(&mut self, start: usize, text: &str, emit: &Listener) {
        let words: Vec<_> = text.split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            return;
        }
        let old = &self.previous;
        let limit = if start == self.start { 0 } else { old.len() };
        let (offset, matched) = (0..=limit)
            .map(|i| {
                let count = old[i..]
                    .iter()
                    .zip(&words)
                    .take_while(|(a, b)| normalized(a) == normalized(b))
                    .count();
                (i, count)
            })
            .max_by_key(|&(i, count)| (count, std::cmp::Reverse(i)))
            .unwrap();
        if start > self.start && matched == 0 {
            self.committed = 0;
        }
        self.committed = self.committed.saturating_sub(offset).min(words.len());
        if matched > self.committed {
            emit(Event::Committed(words[self.committed..matched].join(" ")));
            self.committed = matched;
        }
        if words != self.previous {
            emit(Event::Partial(words.join(" ")))
        }
        self.previous = words;
        self.start = start;
    }
}

/// Inspect 20 ms frames and split speech at 600 ms of quiet.
#[derive(Default)]
pub(crate) struct Phrases {
    pub cursor: usize,
    start: Option<usize>,
    last_voice: usize,
}
impl Phrases {
    pub fn next(&mut self, audio: &[f32], rate: usize) -> Option<std::ops::Range<usize>> {
        let frame = rate / 50;
        while self.cursor + frame <= audio.len() {
            let samples = &audio[self.cursor..self.cursor + frame];
            let voiced = samples.iter().map(|v| v * v).sum::<f32>() / frame as f32 > 0.0001;
            if voiced {
                self.start
                    .get_or_insert(self.cursor.saturating_sub(rate / 10));
                self.last_voice = self.cursor + frame;
            }
            self.cursor += frame;
            if self.start.is_some() && self.cursor - self.last_voice >= rate * 3 / 5 {
                return Some(self.start.take().unwrap()..self.cursor);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_words_and_rolling_overlap() {
        let (tx, rx) = std::sync::mpsc::channel();
        let emit: Listener = Arc::new(move |event| tx.send(event).unwrap());
        let mut agreement = Agreement::default();
        for (start, text) in [
            (0, "go to sh"),
            (0, "go to school"),
            (1, "to school today"),
            (2, "school today."),
            (3, "school today."),
        ] {
            agreement.update(start, text, &emit);
        }
        let commits: Vec<_> = rx
            .try_iter()
            .filter_map(|e| {
                if let Event::Committed(s) = e {
                    Some(s)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(commits, ["go to", "school", "today."]);
    }

    #[test]
    fn wait_for_silence_and_emit_once() {
        let mut phrases = Phrases::default();
        let mut audio = vec![0.0; 1000];
        audio.extend(vec![0.2; 500]);
        audio.extend(vec![0.0; 580]);
        assert_eq!(phrases.next(&audio, 1000), None);
        audio.extend(vec![0.0; 20]);
        assert_eq!(phrases.next(&audio, 1000), Some(900..2100));
        assert_eq!(phrases.next(&audio, 1000), None);
    }
}
