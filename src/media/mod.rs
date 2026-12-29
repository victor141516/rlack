//! Playing a file's sound and video in rlack: a thread fetches and decodes
//! it a little ahead, the system's output plays the sound, and the
//! interface shows the picture the sound has got to.

mod container;
mod output;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use egui::ColorImage;
use openh264::OpenH264API;
use openh264::decoder::{DecodedYUV, Decoder, DecoderConfig, Flush};
use openh264::formats::YUVSource;

pub use container::Fetch;
use container::{Media, Stream, Unit, Whole};
use output::{Line, Output, Voice};

/// Where a file's sound and video can be had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// An MP4, by its address.
    Whole(String),
    /// A stream's list, by its address.
    Stream(String),
}

/// How much is decoded ahead: seconds of sound, and pictures.
const SOUND_AHEAD: f64 = 0.5;
const PICTURES_AHEAD: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Loading,
    Ready,
    /// Why it can't play.
    Failed(String),
}

/// What the interface and the decoding thread share.
struct State {
    stage: Stage,
    playing: bool,
    ended: bool,
    muted: bool,
    stop: bool,
    /// Where to go, once the thread gets to it.
    seek: Option<f64>,
    duration: f64,
    clock: Clock,
    pictures: VecDeque<(f64, ColorImage)>,
    /// The next picture shows whatever the time, as after a seek.
    fresh: bool,
}

/// The time, from `base` on: the sound's, or without sound the wall's.
struct Clock {
    base: f64,
    /// How fast it goes: 2 for twice.
    speed: f64,
    line: Option<Arc<Line>>,
    /// Without sound: the time gone by, and since when it runs.
    gone: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> f64 {
        self.base
            + match &self.line {
                Some(line) => line.elapsed(),
                None => self.speed * (self.gone + self.since.map_or(Duration::ZERO, |since| since.elapsed())).as_secs_f64(),
            }
    }

    fn set_speed(&mut self, speed: f64) {
        match &self.line {
            Some(line) => line.set_speed(speed),
            // What has gone by went at the speed there was.
            None => self.set(self.now()),
        }
        self.speed = speed;
    }

    fn run(&mut self, on: bool) {
        if let Some(line) = &self.line {
            line.running.store(on, Ordering::Relaxed);
        }
        self.gone += self.since.take().map_or(Duration::ZERO, |since| since.elapsed());
        self.since = on.then(Instant::now);
    }

    fn set(&mut self, at: f64) {
        self.base = at;
        self.gone = Duration::ZERO;
        self.since = self.since.map(|_| Instant::now());
        if let Some(line) = &self.line {
            line.clear();
        }
    }
}

struct Shared {
    state: Mutex<State>,
    /// The thread has something to do.
    wake: Condvar,
    ctx: egui::Context,
}

/// A file playing; dropped, it stops.
pub struct Player {
    /// The file's id.
    pub file: String,
    /// Which of the videos among the messages it plays in; `None` in the
    /// viewer alone, and for sound.
    pub spot: Option<egui::Id>,
    shared: Arc<Shared>,
    picture: RefCell<Option<egui::TextureHandle>>,
}

impl Player {
    /// Fetches a file and plays it from its start.
    pub fn open(file: &str, spot: Option<egui::Id>, source: Source, fetch: Fetch, muted: bool, ctx: &egui::Context) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                stage: Stage::Loading,
                playing: true,
                ended: false,
                muted,
                stop: false,
                seek: None,
                duration: 0.0,
                clock: Clock { base: 0.0, speed: 1.0, line: None, gone: Duration::ZERO, since: None },
                pictures: VecDeque::new(),
                fresh: true,
            }),
            wake: Condvar::new(),
            ctx: ctx.clone(),
        });
        let worker = shared.clone();
        let spawned = std::thread::Builder::new().name("media".to_owned()).spawn(move || {
            if let Err(error) = decode(&worker, source, fetch) {
                log::warn!("playing a file: {error:#}");
                worker.state.lock().expect("player").stage = Stage::Failed(format!("{error:#}"));
                worker.ctx.request_repaint();
            }
        });
        if let Err(error) = spawned {
            shared.state.lock().expect("player").stage = Stage::Failed(error.to_string());
        }
        Self { file: file.to_owned(), spot, shared, picture: RefCell::default() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared.state.lock().expect("player")
    }

    pub fn stage(&self) -> Stage {
        self.state().stage.clone()
    }

    pub fn playing(&self) -> bool {
        self.state().playing
    }

    /// Where it is and how long it is, in seconds.
    pub fn progress(&self) -> (f64, f64) {
        let state = self.state();
        let at = state.seek.unwrap_or_else(|| state.clock.now());
        (at.clamp(0.0, state.duration), state.duration)
    }

    /// Plays or pauses; at its end, plays again.
    pub fn toggle(&self) {
        let mut state = self.state();
        state.playing = !state.playing;
        if state.playing && state.ended {
            state.seek = Some(0.0);
            state.ended = false;
        }
        let on = state.playing && state.seek.is_none();
        state.clock.run(on);
        drop(state);
        self.shared.wake.notify_one();
        self.shared.ctx.request_repaint();
    }

    pub fn pause(&self) {
        if self.playing() {
            self.toggle();
        }
    }

    pub fn seek(&self, at: f64) {
        let mut state = self.state();
        state.seek = Some(at.clamp(0.0, state.duration));
        state.ended = false;
        state.clock.run(false);
        drop(state);
        self.shared.wake.notify_one();
        self.shared.ctx.request_repaint();
    }

    /// How fast it plays: 2 for twice.
    pub fn speed(&self) -> f64 {
        self.state().clock.speed
    }

    pub fn set_speed(&self, speed: f64) {
        self.state().clock.set_speed(speed);
        self.shared.ctx.request_repaint();
    }

    pub fn mute(&self, on: bool) {
        let mut state = self.state();
        state.muted = on;
        if let Some(line) = &state.clock.line {
            line.muted.store(on, Ordering::Relaxed);
        }
    }

    /// The picture for now, and a repaint when the next is due.
    pub fn picture(&self) -> Option<egui::TextureHandle> {
        let mut state = self.state();
        let now = state.clock.now();
        let mut due = None;
        while state.pictures.front().is_some_and(|(at, _)| state.fresh || *at <= now) {
            state.fresh = false;
            due = state.pictures.pop_front();
        }
        if state.playing {
            let next = state.pictures.front().map_or(0.05, |(at, _)| (at - now) / state.clock.speed);
            self.shared.ctx.request_repaint_after(Duration::from_secs_f64(next.clamp(0.004, 0.05)));
        }
        drop(state);
        let mut picture = self.picture.borrow_mut();
        if let Some((_, image)) = due {
            self.shared.wake.notify_one();
            let options = egui::TextureOptions::LINEAR;
            match picture.as_mut() {
                Some(texture) => texture.set(image, options),
                None => *picture = Some(self.shared.ctx.load_texture("video", image, options)),
            }
        }
        picture.clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.state().stop = true;
        self.shared.wake.notify_one();
    }
}

/// H.264 to pictures, each with its time.
struct Eye {
    decoder: Decoder,
    /// The times of the pictures fed and not out yet: they come out in the
    /// order they show, not the one they are fed in.
    times: BinaryHeap<Reverse<u64>>,
}

impl Eye {
    fn new() -> Result<Self> {
        let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
        Ok(Self {
            decoder: Decoder::with_api_config(OpenH264API::from_source(), config)?,
            times: BinaryHeap::new(),
        })
    }

    /// Feeds a picture; one it completes, unless it is for before `from`.
    fn decode(&mut self, unit: &Unit, from: f64) -> Option<(f64, ColorImage)> {
        self.times.push(Reverse(micros(unit.at)));
        match self.decoder.decode(&unit.data) {
            Ok(picture) => {
                let at = seconds(self.times.pop()?.0);
                let Some(picture) = picture else {
                    self.times.push(Reverse(micros(at)));
                    return None;
                };
                (at >= from).then(|| (at, image(&picture)))
            }
            Err(error) => {
                log::debug!("video: {error}");
                None
            }
        }
    }

    /// The pictures still inside, after the last was fed.
    fn rest(&mut self, from: f64) -> Vec<(f64, ColorImage)> {
        let left = self.decoder.flush_remaining().unwrap_or_default();
        let times = std::iter::from_fn(|| self.times.pop()).map(|Reverse(at)| seconds(at));
        times.zip(&left).filter(|(at, _)| *at >= from).map(|(at, picture)| (at, image(picture))).collect()
    }
}

fn micros(seconds: f64) -> u64 {
    (seconds.max(0.0) * 1e6).round() as u64
}

fn seconds(micros: u64) -> f64 {
    micros as f64 / 1e6
}

pub fn image(picture: &DecodedYUV<'_>) -> ColorImage {
    let (width, height) = picture.dimensions();
    let mut pixels = vec![0; width * height * 4];
    picture.write_rgba8(&mut pixels);
    ColorImage::from_rgba_premultiplied([width, height], &pixels)
}

/// The decoding thread, until the player goes.
fn decode(shared: &Shared, source: Source, fetch: Fetch) -> Result<()> {
    let mut media = match source {
        Source::Whole(address) => {
            Media::Whole(Whole::open(fetch(&address).recv().context("the connection closed")??)?)
        }
        Source::Stream(address) => Media::Stream(Stream::open(&address, fetch)?),
    };
    let mut eye = media.has_video().then(Eye::new).transpose()?;
    // Without an output, a video plays silently; sound alone can't.
    let output = match (media.sound(), Output::open()) {
        (Some(sound), Ok(output)) => Some((Voice::new(sound, output.rate)?, output)),
        (Some(_), Err(error)) if eye.is_none() => return Err(error.context("there is nowhere to play sound")),
        (_, Err(error)) => {
            log::warn!("sound output: {error:#}");
            None
        }
        (None, _) => None,
    };
    let (mut voice, output) = output.map_or((None, None), |(voice, output)| (Some(voice), Some(output)));

    let mut state = shared.state.lock().expect("player");
    state.stage = Stage::Ready;
    state.duration = media.duration();
    state.clock.line = output.as_ref().map(|output| output.line.clone());
    if let Some(line) = &state.clock.line {
        line.muted.store(state.muted, Ordering::Relaxed);
        line.set_speed(state.clock.speed);
    }
    let on = state.playing && state.seek.is_none();
    state.clock.run(on);
    shared.ctx.request_repaint();

    // What is before this isn't shown: the way to where a seek went.
    let mut from = 0.0;
    let (mut heard, mut seen) = (voice.is_none(), eye.is_none());
    while !state.stop {
        if let Some(at) = state.seek.take() {
            state.pictures.clear();
            state.fresh = true;
            state.clock.set(at);
            drop(state);
            media.seek(at);
            if eye.is_some() {
                eye = Some(Eye::new()?);
            }
            if let Some(voice) = &mut voice {
                voice.reset()?;
            }
            from = at;
            (heard, seen) = (voice.is_none(), eye.is_none());
            state = shared.state.lock().expect("player");
            let on = state.playing && state.seek.is_none();
            state.clock.run(on);
            continue;
        }
        let line = output.as_ref().map(|output| &output.line);
        if !heard && let (Some(voice), Some(line)) = (&mut voice, line) && line.waiting() < SOUND_AHEAD {
            drop(state);
            match media.next_audio()? {
                Some(unit) if unit.at + 0.03 < from => {}
                Some(unit) => line.push(voice.decode(&unit.data)?),
                None => {
                    heard = true;
                    line.finished.store(true, Ordering::Relaxed);
                }
            }
            state = shared.state.lock().expect("player");
        } else if !seen && let Some(eye) = &mut eye && state.pictures.len() < PICTURES_AHEAD {
            drop(state);
            let pictures = match media.next_video()? {
                Some(unit) => eye.decode(&unit, from).into_iter().collect(),
                None => {
                    seen = true;
                    eye.rest(from)
                }
            };
            state = shared.state.lock().expect("player");
            if state.seek.is_none() && !pictures.is_empty() {
                state.pictures.extend(pictures);
                if state.fresh {
                    shared.ctx.request_repaint();
                }
            }
        } else {
            let silent = line.is_none_or(|line| line.waiting() == 0.0);
            let over = heard && seen && silent && state.pictures.is_empty() && state.clock.now() >= state.duration - 0.05;
            if over && !state.ended {
                state.ended = true;
                state.playing = false;
                state.clock.run(false);
                shared.ctx.request_repaint();
            }
            let nap = Duration::from_millis(if state.playing { 10 } else { 200 });
            state = shared.wake.wait_timeout(state, nap).expect("player").0;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::container::tests::{MP4, stream};
    use super::*;

    /// Every picture comes out once, in the order it shows, though they are
    /// stored in another.
    #[test]
    fn pictures_come_out_in_order() {
        for mut media in [Media::Whole(Whole::open(MP4.to_vec()).unwrap()), Media::Stream(stream())] {
            let mut eye = Eye::new().unwrap();
            let mut shown = Vec::new();
            while let Some(unit) = media.next_video().unwrap() {
                shown.extend(eye.decode(&unit, 0.0));
            }
            shown.extend(eye.rest(0.0));
            assert_eq!(shown.len(), 45);
            assert!(shown.windows(2).all(|pair| (pair[1].0 - pair[0].0 - 1.0 / 15.0).abs() < 0.001));
            assert_eq!(shown[0].1.resolution(), [96, 64]);
            let distinct = |a: &ColorImage, b: &ColorImage| a.pixels() != b.pixels();
            assert!(distinct(&shown[0].1, &shown[44].1));
        }
    }

    #[test]
    fn a_seek_shows_the_picture_asked_for() {
        let mut media = Media::Whole(Whole::open(MP4.to_vec()).unwrap());
        media.seek(1.5);
        let mut eye = Eye::new().unwrap();
        let first = loop {
            if let Some(picture) = eye.decode(&media.next_video().unwrap().unwrap(), 1.5) {
                break picture.0;
            }
        };
        assert!((1.5..1.57).contains(&first), "{first}");
    }
}
