//! Sound on its way out: decoded AAC in a queue the system's default
//! output empties, which is also the clock pictures follow.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use fdk_aac::dec::{Decoder, DecoderError, Transport};

use super::container::Sound;

/// The queue between the decoder and the output.
#[derive(Default)]
pub struct Line {
    queue: Mutex<VecDeque<[f32; 2]>>,
    /// Frames sent out since the line was last cleared.
    played: AtomicU64,
    pub running: AtomicBool,
    pub muted: AtomicBool,
    /// No more sound is coming: silence counts as time passing.
    pub finished: AtomicBool,
    rate: u32,
}

impl Line {
    /// The seconds gone by since the line was last cleared.
    pub fn elapsed(&self) -> f64 {
        self.played.load(Ordering::Relaxed) as f64 / f64::from(self.rate.max(1))
    }

    /// The seconds of sound waiting.
    pub fn waiting(&self) -> f64 {
        self.queue.lock().expect("sound").len() as f64 / f64::from(self.rate.max(1))
    }

    pub fn clear(&self) {
        let mut queue = self.queue.lock().expect("sound");
        queue.clear();
        self.played.store(0, Ordering::Relaxed);
        self.finished.store(false, Ordering::Relaxed);
    }

    pub fn push(&self, frames: impl IntoIterator<Item = [f32; 2]>) {
        self.queue.lock().expect("sound").extend(frames);
    }

    fn fill<T: SizedSample + FromSample<f32>>(&self, out: &mut [T], channels: usize) {
        let running = self.running.load(Ordering::Relaxed);
        let muted = self.muted.load(Ordering::Relaxed);
        let finished = self.finished.load(Ordering::Relaxed);
        let mut queue = self.queue.lock().expect("sound");
        let mut gone = 0;
        for frame in out.chunks_mut(channels.max(1)) {
            let next = if running { queue.pop_front() } else { None };
            if next.is_some() || (running && finished) {
                gone += 1;
            }
            let [left, right] = next.filter(|_| !muted).unwrap_or_default();
            match frame {
                [one] => *one = T::from_sample((left + right) / 2.0),
                [first, second, rest @ ..] => {
                    *first = T::from_sample(left);
                    *second = T::from_sample(right);
                    rest.fill(T::from_sample(0.0));
                }
                [] => {}
            }
        }
        self.played.fetch_add(gone, Ordering::Relaxed);
    }
}

/// The system's default output, playing a [`Line`] while it lives.
pub struct Output {
    pub line: Arc<Line>,
    pub rate: u32,
    _stream: cpal::Stream,
}

impl Output {
    pub fn open() -> Result<Self> {
        let device = cpal::default_host().default_output_device().context("no sound output")?;
        let config = device.default_output_config()?;
        let rate = config.sample_rate();
        let line = Arc::new(Line { rate, ..Line::default() });
        let stream = match config.sample_format() {
            SampleFormat::F32 => play::<f32>(&device, config.into(), &line),
            SampleFormat::I16 => play::<i16>(&device, config.into(), &line),
            SampleFormat::I32 => play::<i32>(&device, config.into(), &line),
            SampleFormat::U16 => play::<u16>(&device, config.into(), &line),
            other => bail!("an output that takes {other}"),
        }?;
        stream.play()?;
        Ok(Self { line, rate, _stream: stream })
    }
}

fn play<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, line: &Arc<Line>) -> Result<cpal::Stream> {
    let line = line.clone();
    let channels = usize::from(config.channels);
    let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| line.fill(out, channels);
    Ok(device.build_output_stream(config, fill, |error| log::warn!("sound output: {error}"), None)?)
}

/// AAC to stereo at the output's rate.
pub struct Voice {
    decoder: Decoder,
    sound: Sound,
    rate: u32,
    /// Where the next output frame is, in input frames after `last`.
    offset: f64,
    last: [f32; 2],
}

impl Voice {
    pub fn new(sound: Sound, rate: u32) -> Result<Self> {
        Ok(Self { decoder: decoder(sound)?, sound, rate, offset: 0.0, last: [0.0; 2] })
    }

    /// Forgets what came before, for sound from elsewhere.
    pub fn reset(&mut self) -> Result<()> {
        self.decoder = decoder(self.sound)?;
        self.offset = 0.0;
        self.last = [0.0; 2];
        Ok(())
    }

    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<[f32; 2]>> {
        let mut out = Vec::new();
        let mut rest = data;
        while !rest.is_empty() {
            let taken = self.decoder.fill(rest).map_err(anyhow::Error::msg)?;
            if taken == 0 {
                break;
            }
            rest = &rest[taken..];
            loop {
                let mut pcm = [0i16; 2048 * 2];
                match self.decoder.decode_frame(&mut pcm) {
                    Ok(()) => {}
                    Err(DecoderError::NOT_ENOUGH_BITS) => break,
                    // A broken frame is a moment of silence, not the end.
                    Err(error) => {
                        log::debug!("sound: {error}");
                        break;
                    }
                }
                let from = self.decoder.stream_info().sampleRate.max(1) as f64;
                let frames = &pcm[..self.decoder.decoded_frame_size().min(pcm.len())];
                self.resample(frames, from / f64::from(self.rate), &mut out);
            }
        }
        Ok(out)
    }

    /// Straight lines between the samples, `step` input frames apart.
    fn resample(&mut self, frames: &[i16], step: f64, out: &mut Vec<[f32; 2]>) {
        for frame in frames.as_chunks::<2>().0 {
            let next = [f32::from(frame[0]) / 32768.0, f32::from(frame[1]) / 32768.0];
            while self.offset < 1.0 {
                let mix = |channel: usize| self.last[channel] + (next[channel] - self.last[channel]) * self.offset as f32;
                out.push([mix(0), mix(1)]);
                self.offset += step;
            }
            self.offset -= 1.0;
            self.last = next;
        }
    }
}

/// An AAC decoder whatever the file's channels, to stereo.
fn decoder(sound: Sound) -> Result<Decoder> {
    let mut decoder = match sound {
        Sound::Raw(config) => {
            let mut decoder = Decoder::new(Transport::Raw);
            decoder.config_raw(&config).map_err(anyhow::Error::msg)?;
            decoder
        }
        Sound::Adts => Decoder::new(Transport::Adts),
    };
    decoder.set_min_output_channels(2).map_err(anyhow::Error::msg)?;
    decoder.set_max_output_channels(2).map_err(anyhow::Error::msg)?;
    Ok(decoder)
}

#[cfg(test)]
mod tests {
    use super::super::container::{Media, Whole, tests};
    use super::*;

    /// Three seconds of a 440 Hz tone, from either container and to either
    /// rate: as long, and as high.
    #[test]
    fn the_tone_survives() {
        for rate in [44100, 48000] {
            let whole = Media::Whole(Whole::open(tests::MP4.to_vec()).unwrap());
            for mut media in [whole, Media::Stream(tests::stream())] {
                let mut voice = Voice::new(media.sound().unwrap(), rate).unwrap();
                let mut sound = Vec::new();
                while let Some(unit) = media.next_audio().unwrap() {
                    sound.extend(voice.decode(&unit.data).unwrap());
                }
                let seconds = sound.len() as f64 / f64::from(rate);
                assert!((seconds - 3.0).abs() < 0.1, "{seconds}");
                let second = &sound[rate as usize..2 * rate as usize];
                let rises = second.windows(2).filter(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0).count();
                assert!((435..=445).contains(&rises), "{rises}");
            }
        }
    }

    #[test]
    fn the_line_keeps_time() {
        let line = Line { rate: 100, ..Line::default() };
        line.push([[1.0, -1.0]; 50]);
        let mut out = [0.0f32; 200];
        line.fill(&mut out, 2);
        assert_eq!((line.elapsed(), line.waiting()), (0.0, 0.5), "still while paused");
        line.running.store(true, Ordering::Relaxed);
        line.fill(&mut out, 2);
        assert_eq!((out[0], out[1], out[199]), (1.0, -1.0, 0.0));
        assert_eq!(line.elapsed(), 0.5, "time waits for sound that is late");
        line.finished.store(true, Ordering::Relaxed);
        line.fill(&mut out, 2);
        assert_eq!(line.elapsed(), 1.5, "and goes on when none is coming");
    }
}
