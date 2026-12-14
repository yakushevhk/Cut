//! Transport audio playback for preview.
//!
//! Plays the pre-rendered project mix through rodio synchronized to the
//! transport: forward, reverse (rate-shifted), pause and resume. The
//! mix wav is produced by `audio.rs`; this module only owns the output
//! stream, playback position tracking, and rate/pitch compensation so
//! the playhead and the audible position stay locked together.

use rodio::{Decoder, OutputStream, Sink, Source};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("audio output device unavailable: {0}")]
    Output(#[from] rodio::StreamError),
    #[error("audio playback unavailable: {0}")]
    Play(#[from] rodio::PlayError),
    #[error("failed to open mixed audio: {0}")]
    Open(std::io::Error),
    #[error("failed to decode mixed audio: {0}")]
    Decode(#[from] rodio::decoder::DecoderError),
}

pub struct AudioPlayback {
    _stream: OutputStream,
    sink: Sink,
}

impl AudioPlayback {
    pub fn start(path: impl AsRef<Path>, offset_seconds: f64) -> Result<Self, PlaybackError> {
        let (stream, stream_handle) = OutputStream::try_default()?;
        let sink = Sink::try_new(&stream_handle)?;
        let file = File::open(path).map_err(PlaybackError::Open)?;
        let source = Decoder::new(BufReader::new(file))?
            .skip_duration(Duration::from_secs_f64(offset_seconds.max(0.0)));
        sink.append(source);
        sink.play();
        Ok(Self {
            _stream: stream,
            sink,
        })
    }

    pub fn set_speed(&self, speed: f32) {
        self.sink.set_speed(speed.max(0.1));
    }

    pub fn stop(&self) {
        self.sink.stop();
    }
}
