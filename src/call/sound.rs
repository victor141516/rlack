//! The two ends of a huddle's sound: the microphone, cleaned of echo and
//! noise and encoded in Opus, and the speakers.
//!
//! Everything is mono at 48 kHz in between; each device is met at its own
//! rate. Echo is what the microphone picks up of what the speakers play, so
//! the canceller is told that as it plays.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

pub const RATE: u32 = 48_000;
/// What goes in a packet: 20 ms.
pub const FRAME_TIME: Duration = Duration::from_millis(20);
const FRAME: usize = 960;
/// The echo canceller takes 10 ms at a time.
const BLOCK: usize = 480;
/// What waits to be played before it starts, so that packets a little late
/// aren't heard as gaps; and the most that does.
const CUSHION: usize = 6 * BLOCK;
const FULL: usize = 25 * BLOCK;

/// The devices a huddle uses, by name; the system's when not chosen, or when
/// the chosen one isn't there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Devices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub camera: Option<String>,
}

fn name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|description| description.name().to_owned())
}

/// The names of the microphones and the speakers there are.
pub fn devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let named = |devices: Vec<cpal::Device>| {
        let mut names: Vec<String> = devices.iter().filter_map(name).collect();
        names.sort();
        names.dedup();
        names
    };
    let inputs = host.input_devices().map(Iterator::collect).unwrap_or_default();
    let outputs = host.output_devices().map(Iterator::collect).unwrap_or_default();
    (named(inputs), named(outputs))
}

/// From one rate to another, along straight lines between the samples.
struct Resampler {
    /// Input samples for each output one.
    step: f64,
    /// Where the next output sample is, after `last`.
    offset: f64,
    last: f32,
    next: f32,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        // Starts by taking a sample.
        Self { step: f64::from(from) / f64::from(to.max(1)), offset: 1.0, last: 0.0, next: 0.0 }
    }

    /// The next output sample; `more` gives the input ones, until there are
    /// none.
    fn pull(&mut self, mut more: impl FnMut() -> Option<f32>) -> Option<f32> {
        while self.offset >= 1.0 {
            let next = more()?;
            self.last = std::mem::replace(&mut self.next, next);
            self.offset -= 1.0;
        }
        let sample = self.last + (self.next - self.last) * self.offset as f32;
        self.offset += self.step;
        Some(sample)
    }
}

/// Takes the echo and the noise out of what the microphone hears, and evens
/// out how loud it is, as browsers do.
pub struct Cleaner(Mutex<sonora::AudioProcessing>);

impl Cleaner {
    pub fn new() -> Self {
        use sonora::config::{AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression};
        let config = sonora::Config {
            high_pass_filter: Some(HighPassFilter::default()),
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(GainController2 {
                adaptive_digital: Some(AdaptiveDigital::default()),
                ..GainController2::default()
            }),
            ..sonora::Config::default()
        };
        let format = sonora::StreamConfig::new(RATE, 1);
        Self(Mutex::new(
            sonora::AudioProcessing::builder().config(config).capture_config(format).render_config(format).build(),
        ))
    }

    /// `block` is being played.
    fn played(&self, block: &[f32]) {
        let mut out = [0.0; BLOCK];
        let mut processing = self.0.lock().expect("sound");
        if let Err(error) = processing.process_render_f32(&[block], &mut [&mut out]) {
            log::debug!("echo: {error}");
        }
    }

    /// `block`, just heard, cleaned.
    fn heard(&self, block: &[f32]) -> [f32; BLOCK] {
        let mut out = [0.0; BLOCK];
        let mut processing = self.0.lock().expect("sound");
        if let Err(error) = processing.process_capture_f32(&[block], &mut [&mut out]) {
            log::debug!("echo: {error}");
            out.copy_from_slice(block);
        }
        out
    }
}

/// Our voice on its way out: whatever device is open, a frame every 20 ms,
/// of silence while muted. The server drops who goes quiet.
pub struct Microphone {
    chunks: mpsc::Sender<Vec<f32>>,
    /// How loud we are, for [`Microphone::talking`].
    level: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
    stream: Option<cpal::Stream>,
    /// The device went away.
    lost: Arc<AtomicBool>,
}

impl Microphone {
    /// Sends each frame, encoded, to `frames`, until dropped.
    pub fn new(cleaner: Arc<Cleaner>, muted: bool, frames: UnboundedSender<Vec<u8>>) -> Result<Self> {
        let mut encoder = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)?;
        encoder.set_bitrate(opus::Bitrate::Bits(40_000))?;
        encoder.set_inband_fec(true)?;
        encoder.set_packet_loss_perc(5)?;
        let (chunks, incoming) = mpsc::channel::<Vec<f32>>();
        let level = Arc::new(AtomicU32::new(0));
        let muted = Arc::new(AtomicBool::new(muted));
        let shared = (level.clone(), muted.clone());
        std::thread::Builder::new().name("huddle-voice".to_owned()).spawn(move || {
            let (level, muted) = shared;
            let mut waiting: VecDeque<f32> = VecDeque::new();
            let mut frame: Vec<f32> = Vec::with_capacity(FRAME);
            loop {
                match incoming.recv_timeout(5 * FRAME_TIME) {
                    Ok(chunk) => waiting.extend(chunk),
                    // No microphone, or one that stopped: silence.
                    Err(RecvTimeoutError::Timeout) => waiting.extend([0.0; 5 * FRAME]),
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                while waiting.len() >= BLOCK {
                    let block: Vec<f32> = waiting.drain(..BLOCK).collect();
                    frame.extend(cleaner.heard(&block));
                    if frame.len() < FRAME {
                        continue;
                    }
                    if muted.load(Ordering::Relaxed) {
                        frame.fill(0.0);
                    }
                    let power = frame.iter().map(|sample| sample * sample).sum::<f32>() / FRAME as f32;
                    level.store(power.sqrt().to_bits(), Ordering::Relaxed);
                    match encoder.encode_vec_float(&frame, 1275) {
                        Ok(packet) => {
                            if frames.send(packet).is_err() {
                                return;
                            }
                        }
                        Err(error) => log::warn!("huddle voice: {error}"),
                    }
                    frame.clear();
                }
            }
        })?;
        Ok(Self { chunks, level, muted, stream: None, lost: Arc::default() })
    }

    /// Whether we are saying something.
    pub fn talking(&self) -> bool {
        f32::from_bits(self.level.load(Ordering::Relaxed)) > 0.02
    }

    /// Whether its device went away since it was opened.
    pub fn lost(&self) -> bool {
        self.lost.swap(false, Ordering::Relaxed)
    }

    /// Listens to the device `wanted`, in place of the one before.
    pub fn open(&mut self, wanted: Option<&str>) -> Result<()> {
        self.stream = None;
        if crate::snapshot::enabled() {
            crate::snapshot::hum(self.chunks.clone());
            return Ok(());
        }
        let host = cpal::default_host();
        let chosen = wanted.and_then(|wanted| host.input_devices().ok()?.find(|device| name(device).as_deref() == Some(wanted)));
        let device = chosen.or_else(|| host.default_input_device()).context("no microphone")?;
        let config = device.default_input_config()?;
        let format = config.sample_format();
        let stream = match format {
            SampleFormat::F32 => self.listen::<f32>(&device, config.into()),
            SampleFormat::I16 => self.listen::<i16>(&device, config.into()),
            SampleFormat::I32 => self.listen::<i32>(&device, config.into()),
            SampleFormat::U16 => self.listen::<u16>(&device, config.into()),
            other => bail!("a microphone that gives {other}"),
        }?;
        stream.play()?;
        self.stream = Some(stream);
        Ok(())
    }

    fn listen<T: SizedSample>(&self, device: &cpal::Device, config: cpal::StreamConfig) -> Result<cpal::Stream>
    where
        f32: FromSample<T>,
    {
        let chunks = self.chunks.clone();
        let channels = usize::from(config.channels.max(1));
        let mut resampler = Resampler::new(config.sample_rate, RATE);
        let hear = move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mut frames = data.chunks_exact(channels);
            // Several microphones in one make a voice between them.
            let mut more = || {
                let frame = frames.next()?;
                Some(frame.iter().map(|&sample| f32::from_sample(sample)).sum::<f32>() / channels as f32)
            };
            let mut chunk = Vec::with_capacity(data.len());
            while let Some(sample) = resampler.pull(&mut more) {
                chunk.push(sample);
            }
            let _ = chunks.send(chunk);
        };
        let lost = self.lost.clone();
        let failed = move |error: cpal::Error| {
            log::warn!("microphone: {error}");
            lost.store(true, Ordering::Relaxed);
        };
        Ok(device.build_input_stream(config, hear, failed, None)?)
    }
}

/// What the others say, waiting to be played.
struct Queue {
    samples: VecDeque<f32>,
    /// Waiting for [`CUSHION`] to build up.
    filling: bool,
}

/// The speakers, whatever device is open.
pub struct Speaker {
    queue: Mutex<Queue>,
    cleaner: Arc<Cleaner>,
    lost: AtomicBool,
}

impl Speaker {
    pub fn new(cleaner: Arc<Cleaner>) -> Arc<Self> {
        let queue = Mutex::new(Queue { samples: VecDeque::new(), filling: true });
        Arc::new(Self { queue, cleaner, lost: AtomicBool::new(false) })
    }

    fn push(&self, samples: &[f32]) {
        let mut queue = self.queue.lock().expect("sound");
        queue.samples.extend(samples);
        // Too far behind: catch up.
        if queue.samples.len() > FULL {
            let extra = queue.samples.len() - CUSHION;
            queue.samples.drain(..extra);
        }
        queue.filling &= queue.samples.len() < CUSHION;
    }

    fn pop(queue: &mut Queue) -> f32 {
        if queue.filling {
            return 0.0;
        }
        queue.samples.pop_front().unwrap_or_else(|| {
            queue.filling = true;
            0.0
        })
    }

    pub fn lost(&self) -> bool {
        self.lost.swap(false, Ordering::Relaxed)
    }

    /// Plays on the device `wanted` while the stream it returns lives;
    /// snapshots play nowhere.
    pub fn open(self: &Arc<Self>, wanted: Option<&str>) -> Result<Option<cpal::Stream>> {
        if crate::snapshot::enabled() {
            let mut player = Player::new(self.clone(), RATE);
            crate::snapshot::record(move || player.next());
            return Ok(None);
        }
        let host = cpal::default_host();
        let chosen = wanted.and_then(|wanted| host.output_devices().ok()?.find(|device| name(device).as_deref() == Some(wanted)));
        let device = chosen.or_else(|| host.default_output_device()).context("no speakers")?;
        let config = device.default_output_config()?;
        let stream = match config.sample_format() {
            SampleFormat::F32 => self.play::<f32>(&device, config.into()),
            SampleFormat::I16 => self.play::<i16>(&device, config.into()),
            SampleFormat::I32 => self.play::<i32>(&device, config.into()),
            SampleFormat::U16 => self.play::<u16>(&device, config.into()),
            other => bail!("speakers that take {other}"),
        }?;
        stream.play()?;
        Ok(Some(stream))
    }

    fn play<T: SizedSample + FromSample<f32>>(
        self: &Arc<Self>,
        device: &cpal::Device,
        config: cpal::StreamConfig,
    ) -> Result<cpal::Stream> {
        let channels = usize::from(config.channels.max(1));
        let mut player = Player::new(self.clone(), config.sample_rate);
        let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            for frame in out.chunks_mut(channels) {
                frame.fill(T::from_sample(player.next()));
            }
        };
        let speaker = self.clone();
        let failed = move |error: cpal::Error| {
            log::warn!("speakers: {error}");
            speaker.lost.store(true, Ordering::Relaxed);
        };
        Ok(device.build_output_stream(config, fill, failed, None)?)
    }
}

/// Takes the queue at a device's rate, telling the echo canceller.
struct Player {
    speaker: Arc<Speaker>,
    resampler: Resampler,
    block: Vec<f32>,
}

impl Player {
    fn new(speaker: Arc<Speaker>, rate: u32) -> Self {
        Self { speaker, resampler: Resampler::new(RATE, rate), block: Vec::with_capacity(BLOCK) }
    }

    fn next(&mut self) -> f32 {
        let Self { speaker, resampler, block } = self;
        let sample = resampler.pull(|| {
            let sample = Speaker::pop(&mut speaker.queue.lock().expect("sound"));
            block.push(sample);
            Some(sample)
        });
        if block.len() >= BLOCK {
            speaker.cleaner.played(&block[..BLOCK]);
            block.drain(..BLOCK);
        }
        sample.unwrap_or_default()
    }
}

/// Someone calling: two notes every three seconds, while it lives.
pub struct Ring(Arc<AtomicBool>);

impl Ring {
    pub fn start() -> Option<Self> {
        if crate::snapshot::enabled() {
            return None;
        }
        let over = Arc::new(AtomicBool::new(false));
        let ended = over.clone();
        let speaker = crate::settings::load().huddles.speaker;
        let play = move || -> Result<()> {
            let queue = Speaker::new(Arc::new(Cleaner::new()));
            let _stream = queue.open(speaker.as_deref())?;
            let mut at = 0u32;
            while !ended.load(Ordering::Relaxed) {
                queue.push(&(at..at + 5 * BLOCK as u32).map(ring).collect::<Vec<_>>());
                at += 5 * BLOCK as u32;
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        };
        let played = std::thread::Builder::new().name("huddle-ring".to_owned()).spawn(move || {
            if let Err(error) = play() {
                log::warn!("ringing: {error:#}");
            }
        });
        played.ok().map(|_| Self(over))
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// The ring's sample `at`: each note fades as a bell's does.
fn ring(at: u32) -> f32 {
    let time = (at % (3 * RATE)) as f32 / RATE as f32;
    [(0.0, 659.3), (0.22, 880.0)]
        .into_iter()
        .filter(|(start, _)| time >= *start)
        .map(|(start, pitch)| {
            let time = time - start;
            (time * pitch * std::f32::consts::TAU).sin() * (-5.0 * time).exp() * 0.2
        })
        .sum()
}

/// Decodes what the others say, making up for the packets that get lost.
pub struct Listener {
    decoder: opus::Decoder,
    next: Option<u16>,
    /// As long as a packet can be.
    pcm: Vec<f32>,
}

impl Listener {
    pub fn new() -> Result<Self> {
        let decoder = opus::Decoder::new(RATE, opus::Channels::Mono)?;
        Ok(Self { decoder, next: None, pcm: vec![0.0; 6 * FRAME] })
    }

    pub fn hear(&mut self, sequence: u16, packet: &[u8], speaker: &Speaker) {
        let missed = self.next.map_or(0, |next| sequence.wrapping_sub(next));
        // Before what has already been played.
        if missed > u16::MAX / 2 {
            return;
        }
        // After a long gap there is nothing to make up from.
        if (1..=5).contains(&missed) {
            for left in (0..missed).rev() {
                // The packet carries a rough copy of the one before it.
                let (data, copy) = if left == 0 { (packet, true) } else { (&[][..], false) };
                if let Ok(length) = self.decoder.decode_float(data, &mut self.pcm[..FRAME], copy) {
                    speaker.push(&self.pcm[..length]);
                }
            }
        }
        match self.decoder.decode_float(packet, &mut self.pcm, false) {
            Ok(length) => speaker.push(&self.pcm[..length]),
            Err(error) => log::debug!("huddle sound: {error}"),
        }
        self.next = Some(sequence.wrapping_add(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(length: usize) -> Vec<f32> {
        (0..length).map(|at| (at as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.3).collect()
    }

    fn rises(samples: &[f32]) -> usize {
        samples.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count()
    }

    #[test]
    fn rates_keep_the_pitch_and_the_length() {
        let second = tone(RATE as usize);
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let mut input = second.iter().copied();
            let mut resampler = Resampler::new(RATE, rate);
            let out: Vec<f32> = std::iter::from_fn(|| resampler.pull(|| input.next())).collect();
            assert!(out.len().abs_diff(rate as usize) <= 3, "{rate}: {}", out.len());
            assert!((438..=441).contains(&rises(&out)), "{rate}");
        }
    }

    /// Packets get lost, repeated and out of order: what is played keeps its
    /// length and its pitch.
    #[test]
    fn lost_packets_leave_no_hole() {
        let mut encoder = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        encoder.set_inband_fec(true).unwrap();
        encoder.set_packet_loss_perc(20).unwrap();
        let speaker = Speaker::new(Arc::new(Cleaner::new()));
        let mut listener = Listener::new().unwrap();
        let mut heard = Vec::new();
        for (index, frame) in tone(RATE as usize).chunks(FRAME).enumerate() {
            let packet = encoder.encode_vec_float(frame, 1275).unwrap();
            let sequence = 65_530u16.wrapping_add(index as u16);
            if index % 10 == 5 {
                continue;
            }
            listener.hear(sequence, &packet, &speaker);
            if index % 7 == 0 {
                listener.hear(sequence, &packet, &speaker);
            }
            heard.extend(speaker.queue.lock().unwrap().samples.drain(..));
        }
        assert_eq!(heard.len(), RATE as usize);
        assert!((425..=465).contains(&rises(&heard)), "{}", rises(&heard));
    }

    #[test]
    fn the_queue_waits_catches_up_and_waits_again() {
        let speaker = Speaker::new(Arc::new(Cleaner::new()));
        let pop = || Speaker::pop(&mut speaker.queue.lock().unwrap());
        speaker.push(&[1.0; CUSHION - 1]);
        assert_eq!(pop(), 0.0, "still filling");
        speaker.push(&[1.0]);
        assert_eq!(pop(), 1.0);
        speaker.push(&[1.0; FULL]);
        assert_eq!(speaker.queue.lock().unwrap().samples.len(), CUSHION);
        for _ in 0..CUSHION {
            assert_eq!(pop(), 1.0);
        }
        assert_eq!(pop(), 0.0, "ran out");
        speaker.push(&[1.0; BLOCK]);
        assert_eq!(pop(), 0.0, "filling again");
    }

    /// What the speakers play comes back in the microphone, late and
    /// quieter, and is taken out.
    #[test]
    fn the_echo_goes() {
        let mut seed = 1u32;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 0.4 - 0.2
        };
        let played: Vec<f32> = (0..6 * RATE as usize).map(|_| noise()).collect();
        let late = 40 * RATE as usize / 1000;
        let power = |samples: &[f32]| samples.iter().map(|sample| sample * sample).sum::<f32>();
        let cleaner = Cleaner::new();
        let mut out = Vec::new();
        for (at, block) in played.as_chunks::<BLOCK>().0.iter().enumerate() {
            cleaner.played(block);
            let echo = |at: usize| if at < late { 0.0 } else { played[at - late] * 0.5 };
            let heard: Vec<f32> = (at * BLOCK..(at + 1) * BLOCK).map(echo).collect();
            out.extend(cleaner.heard(&heard));
        }
        let end = 4 * RATE as usize..;
        let echo = power(&played[end.clone()]) * 0.25;
        assert!(power(&out[end]) < echo / 100.0, "20 dB less");
    }
}
