//! Where the pictures and sound of a file come from: an MP4 fetched whole,
//! or the stream (HLS: MPEG-TS pieces of a few seconds) Slack makes of
//! longer or newer kinds of video. Either gives H.264 pictures and AAC
//! sound, one unit at a time and each at its own pace.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use re_mp4::{Sample, StsdBoxContent, TrackKind};

/// Fetches an address, the answer sent once it is here.
pub type Fetch = Box<dyn Fn(&str) -> Receiver<Result<Vec<u8>>> + Send>;

/// The tallest picture worth fetching of a stream's.
const TALLEST: u32 = 1080;

/// A picture (H.264, as Annex B) or a piece of sound (one AAC frame) and
/// the second it is for.
#[derive(Clone, Debug)]
pub struct Unit {
    pub at: f64,
    pub data: Vec<u8>,
}

/// How a file's sound is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// Bare frames, described by this `AudioSpecificConfig`.
    Raw([u8; 2]),
    /// Frames that describe themselves.
    Adts,
}

pub enum Media {
    Whole(Whole),
    Stream(Stream),
}

impl Media {
    pub fn duration(&self) -> f64 {
        match self {
            Media::Whole(whole) => whole.duration,
            Media::Stream(stream) => stream.pieces.last().map_or(0.0, |piece| piece.start + piece.length),
        }
    }

    pub fn has_video(&self) -> bool {
        match self {
            Media::Whole(whole) => whole.video.is_some(),
            Media::Stream(stream) => stream.has.0,
        }
    }

    pub fn sound(&self) -> Option<Sound> {
        match self {
            Media::Whole(whole) => whole.audio.as_ref().map(|(_, config)| Sound::Raw(*config)),
            Media::Stream(stream) => stream.has.1.then_some(Sound::Adts),
        }
    }

    pub fn next_video(&mut self) -> Result<Option<Unit>> {
        match self {
            Media::Whole(whole) => whole.next_video(),
            Media::Stream(stream) => stream.next(|stream| &mut stream.video),
        }
    }

    pub fn next_audio(&mut self) -> Result<Option<Unit>> {
        match self {
            Media::Whole(whole) => whole.next_audio(),
            Media::Stream(stream) => stream.next(|stream| &mut stream.audio),
        }
    }

    /// Goes to the last picture before `at` that stands on its own, and to
    /// the sound from there.
    pub fn seek(&mut self, at: f64) {
        match self {
            Media::Whole(whole) => whole.seek(at),
            Media::Stream(stream) => stream.seek(at),
        }
    }
}

/// One of an MP4's tracks, read in order.
struct Track {
    samples: Vec<Sample>,
    next: usize,
}

impl Track {
    fn take(&mut self) -> Option<Sample> {
        let sample = self.samples.get(self.next).copied()?;
        self.next += 1;
        Some(sample)
    }

    fn at(sample: &Sample) -> f64 {
        sample.composition_timestamp as f64 / sample.timescale.max(1) as f64
    }

    fn seek(&mut self, at: f64) {
        let before = |sample: &Sample| sample.is_sync && Self::at(sample) <= at;
        self.next = self.samples.iter().rposition(before).unwrap_or(0);
    }
}

struct Pictures {
    track: Track,
    /// The parameter sets a picture that stands on its own starts with.
    header: Vec<u8>,
    /// How many bytes tell each part's length.
    length: usize,
}

/// An MP4 in memory.
pub struct Whole {
    bytes: Vec<u8>,
    video: Option<Pictures>,
    audio: Option<(Track, [u8; 2])>,
    duration: f64,
}

const START: [u8; 4] = [0, 0, 0, 1];

impl Whole {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let mp4 = re_mp4::Mp4::read_bytes(&bytes).context("reading the MP4")?;
        let mut whole = Self { bytes: Vec::new(), video: None, audio: None, duration: 0.0 };
        for track in mp4.tracks().values() {
            let samples = Track { samples: track.samples.clone(), next: 0 };
            match (track.kind, &track.trak(&mp4).mdia.minf.stbl.stsd.contents) {
                (Some(TrackKind::Video), StsdBoxContent::Avc1(avc)) if whole.video.is_none() => {
                    let sets = avc.avcc.sequence_parameter_sets.iter().chain(&avc.avcc.picture_parameter_sets);
                    let header = sets.flat_map(|set| START.iter().chain(&set.bytes).copied()).collect();
                    let length = usize::from(avc.avcc.length_size_minus_one & 3) + 1;
                    whole.video = Some(Pictures { track: samples, header, length });
                }
                (Some(TrackKind::Video), _) if whole.video.is_none() => bail!("this kind of video"),
                (Some(TrackKind::Audio), StsdBoxContent::Mp4a(aac)) if whole.audio.is_none() => {
                    let Some(esds) = &aac.esds else { continue };
                    let about = &esds.es_desc.dec_config.dec_specific;
                    let config = u16::from(about.profile) << 11 | u16::from(about.freq_index) << 7 | u16::from(about.chan_conf) << 3;
                    whole.audio = Some((samples, config.to_be_bytes()));
                }
                _ => continue,
            }
            whole.duration = whole.duration.max(track.duration as f64 / track.timescale.max(1) as f64);
        }
        if whole.video.is_none() && whole.audio.is_none() {
            bail!("nothing in it to play");
        }
        whole.bytes = bytes;
        Ok(whole)
    }

    fn data(&self, sample: &Sample) -> Result<&[u8]> {
        self.bytes.get(sample.byte_range()).context("the file ends early")
    }

    fn next_video(&mut self) -> Result<Option<Unit>> {
        let Some(video) = &mut self.video else { return Ok(None) };
        let Some(sample) = video.track.take() else { return Ok(None) };
        let length = video.length;
        let mut data = if sample.is_sync { video.header.clone() } else { Vec::new() };
        let mut rest = self.data(&sample)?;
        while rest.len() > length {
            let (size, after) = rest.split_at(length);
            let size = size.iter().fold(0usize, |size, byte| size << 8 | usize::from(*byte));
            let part = after.get(..size).context("a broken picture")?;
            data.extend(START);
            data.extend(part);
            rest = &after[size..];
        }
        Ok(Some(Unit { at: Track::at(&sample), data }))
    }

    fn next_audio(&mut self) -> Result<Option<Unit>> {
        let Some((track, _)) = &mut self.audio else { return Ok(None) };
        let Some(sample) = track.take() else { return Ok(None) };
        Ok(Some(Unit { at: Track::at(&sample), data: self.data(&sample)?.to_vec() }))
    }

    fn seek(&mut self, at: f64) {
        if let Some(video) = &mut self.video {
            video.track.seek(at);
        }
        if let Some((track, _)) = &mut self.audio {
            track.seek(at);
        }
    }
}

/// A few seconds of a stream.
#[derive(Debug, PartialEq)]
struct Piece {
    address: String,
    start: f64,
    length: f64,
}

pub struct Stream {
    fetch: Fetch,
    pieces: Vec<Piece>,
    next: usize,
    /// A piece on its way before it is needed, by its place.
    ahead: Option<(usize, Receiver<Result<Vec<u8>>>)>,
    video: VecDeque<Unit>,
    audio: VecDeque<Unit>,
    /// It has pictures, and sound.
    has: (bool, bool),
    /// The stream's own time at its start.
    zero: Option<f64>,
}

impl Stream {
    pub fn open(address: &str, fetch: Fetch) -> Result<Self> {
        let mut address = address.to_owned();
        let mut list = text(&address, &fetch)?;
        if let Some(best) = best_variant(&list) {
            address = resolve(&address, &best);
            list = text(&address, &fetch)?;
        }
        let pieces: Vec<Piece> = pieces(&list)
            .into_iter()
            .map(|piece| Piece { address: resolve(&address, &piece.address), ..piece })
            .collect();
        if pieces.is_empty() {
            bail!("nothing in it to play");
        }
        let mut stream = Self {
            fetch,
            pieces,
            next: 0,
            ahead: None,
            video: VecDeque::new(),
            audio: VecDeque::new(),
            has: (false, false),
            zero: None,
        };
        stream.load()?;
        stream.has = (!stream.video.is_empty(), !stream.audio.is_empty());
        Ok(stream)
    }

    /// The next piece, waiting for it if need be; false past the last.
    fn load(&mut self) -> Result<bool> {
        let index = self.next;
        let Some(piece) = self.pieces.get(index) else { return Ok(false) };
        let coming = match self.ahead.take() {
            Some((which, coming)) if which == index => coming,
            _ => (self.fetch)(&piece.address),
        };
        let bytes = coming.recv().context("the connection closed")??;
        let (video, audio) = demux(&bytes);
        let first = video.iter().chain(audio.first()).map(|unit| unit.at).fold(f64::INFINITY, f64::min);
        let zero = *self.zero.get_or_insert(first - piece.start);
        let ours = |unit: Unit| Unit { at: unit.at - zero, ..unit };
        self.video.extend(video.into_iter().map(ours));
        self.audio.extend(audio.into_iter().map(ours));
        self.next += 1;
        if let Some(after) = self.pieces.get(self.next) {
            self.ahead = Some((self.next, (self.fetch)(&after.address)));
        }
        Ok(true)
    }

    fn next(&mut self, queue: impl Fn(&mut Self) -> &mut VecDeque<Unit>) -> Result<Option<Unit>> {
        loop {
            if let Some(unit) = queue(self).pop_front() {
                return Ok(Some(unit));
            }
            if !self.load()? {
                return Ok(None);
            }
        }
    }

    fn seek(&mut self, at: f64) {
        self.video.clear();
        self.audio.clear();
        self.next = self.pieces.iter().rposition(|piece| piece.start <= at).unwrap_or(0);
    }
}

/// A list's text: from Slack, or written in the address itself.
fn text(address: &str, fetch: &Fetch) -> Result<String> {
    let bytes = match address.strip_prefix("data:").and_then(|data| data.split_once(";base64,")) {
        Some((_, encoded)) => base64::engine::general_purpose::STANDARD.decode(encoded).context("a broken list")?,
        None => fetch(address).recv().context("the connection closed")??,
    };
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn resolve(base: &str, address: &str) -> String {
    if address.contains(':') {
        return address.to_owned();
    }
    let joined = reqwest::Url::parse(base).and_then(|base| base.join(address));
    joined.map_or_else(|_| address.to_owned(), |url| url.to_string())
}

/// The address of a list's tallest version no taller than [`TALLEST`], or
/// its smallest; `None` for a list of pieces.
fn best_variant(list: &str) -> Option<String> {
    let mut found: Vec<(u32, &str)> = Vec::new();
    let mut lines = list.lines();
    while let Some(line) = lines.next() {
        let Some(about) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let height = about
            .split(',')
            .find_map(|field| field.strip_prefix("RESOLUTION=")?.split_once('x')?.1.parse().ok())
            .unwrap_or(0);
        if let Some(address) = lines.by_ref().find(|line| !line.is_empty() && !line.starts_with('#')) {
            found.push((height, address.trim()));
        }
    }
    let fits = found.iter().filter(|(height, _)| *height <= TALLEST).max_by_key(|(height, _)| *height);
    fits.or_else(|| found.iter().min_by_key(|(height, _)| *height)).map(|(_, address)| (*address).to_owned())
}

fn pieces(list: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut length = 0.0;
    for line in list.lines().map(str::trim) {
        if let Some(about) = line.strip_prefix("#EXTINF:") {
            length = about.split(',').next().and_then(|length| length.parse().ok()).unwrap_or(0.0);
        } else if !line.is_empty() && !line.starts_with('#') {
            let start = out.last().map_or(0.0, |last| last.start + last.length);
            out.push(Piece { address: line.to_owned(), start, length });
        }
    }
    out
}

/// The pictures and the sound of a piece of MPEG-TS.
fn demux(bytes: &[u8]) -> (Vec<Unit>, Vec<Unit>) {
    const PACKET: usize = 188;
    let (mut table, mut video_id, mut audio_id) = (None, None, None);
    let (mut video, mut audio) = (Vec::new(), Vec::new());
    let (mut picture, mut sound) = (Vec::new(), Vec::new());
    for packet in bytes.as_chunks::<PACKET>().0.iter().filter(|packet| packet[0] == 0x47) {
        let starts = packet[1] & 0x40 != 0;
        let id = u16::from(packet[1] & 0x1f) << 8 | u16::from(packet[2]);
        let mut from = 4;
        if packet[3] & 0x20 != 0 {
            from += 1 + usize::from(packet[4]);
        }
        if packet[3] & 0x10 == 0 || from >= PACKET {
            continue;
        }
        let payload = &packet[from..];
        // Which ids are the tables, the pictures and the sound.
        let section = || payload.get(1 + usize::from(payload[0])..);
        if id == 0 && starts {
            table = section().and_then(|s| Some(u16::from(s.get(10)? & 0x1f) << 8 | u16::from(*s.get(11)?)));
        } else if Some(id) == table && starts {
            if let Some(s) = section().filter(|s| s.len() > 12) {
                let end = (3 + (usize::from(s[1] & 0x0f) << 8 | usize::from(s[2]))).saturating_sub(4).min(s.len());
                let mut at = 12 + (usize::from(s[10] & 0x0f) << 8 | usize::from(s[11]));
                while at + 5 <= end {
                    let stream = u16::from(s[at + 1] & 0x1f) << 8 | u16::from(s[at + 2]);
                    match s[at] {
                        0x1b => video_id = video_id.or(Some(stream)),
                        0x0f => audio_id = audio_id.or(Some(stream)),
                        _ => {}
                    }
                    at += 5 + (usize::from(s[at + 3] & 0x0f) << 8 | usize::from(s[at + 4]));
                }
            }
        } else if Some(id) == video_id {
            if starts {
                video.extend(timed(&std::mem::take(&mut picture)));
            }
            picture.extend(payload);
        } else if Some(id) == audio_id {
            if starts {
                audio.extend(timed(&std::mem::take(&mut sound)).into_iter().flat_map(frames));
            }
            sound.extend(payload);
        }
    }
    video.extend(timed(&picture));
    audio.extend(timed(&sound).into_iter().flat_map(frames));
    (video, audio)
}

/// What a PES packet carries and when it is for.
fn timed(packet: &[u8]) -> Option<Unit> {
    if packet.len() < 14 || packet[..3] != [0, 0, 1] || packet[7] & 0x80 == 0 {
        return None;
    }
    let t = &packet[9..14];
    let ticks = u64::from(t[0] >> 1 & 7) << 30
        | u64::from(t[1]) << 22
        | u64::from(t[2] >> 1) << 15
        | u64::from(t[3]) << 7
        | u64::from(t[4] >> 1);
    let data = packet.get(9 + usize::from(packet[8])..)?.to_vec();
    Some(Unit { at: ticks as f64 / 90_000.0, data })
}

/// The frames of a run of ADTS sound, each at its time.
fn frames(run: Unit) -> Vec<Unit> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let mut out = Vec::new();
    let mut at = run.at;
    let mut rest = run.data.as_slice();
    while rest.len() > 7 && rest[0] == 0xff && rest[1] & 0xf0 == 0xf0 {
        let size = usize::from(rest[3] & 3) << 11 | usize::from(rest[4]) << 3 | usize::from(rest[5] >> 5);
        let Some(&rate) = RATES.get(usize::from(rest[2] >> 2 & 15)) else { break };
        if size < 7 || size > rest.len() {
            break;
        }
        let (frame, after) = rest.split_at(size);
        out.push(Unit { at, data: frame.to_vec() });
        at += 1024.0 / f64::from(rate);
        rest = after;
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const MP4: &[u8] = include_bytes!("test.mp4");
    pub const TS: &[u8] = include_bytes!("test.ts");

    /// The same three seconds, streamed as two pieces of a list that is one
    /// of two versions.
    pub fn stream() -> Stream {
        let fetch: Fetch = Box::new(|address| {
            let (tx, rx) = std::sync::mpsc::channel();
            let answer = match address {
                "https://x.slack.com/f/all.m3u8" => Ok(b"#EXTM3U\n#EXT-X-STREAM-INF:RESOLUTION=4000x2160\nbig.m3u8\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=96x64,FRAME-RATE=15\nsmall.m3u8\n"
                    .to_vec()),
                "https://x.slack.com/f/small.m3u8" => {
                    Ok(b"#EXTM3U\n#EXTINF:3.0,\nhttps://x.slack.com/f/1.ts\n#EXT-X-ENDLIST\n".to_vec())
                }
                "https://x.slack.com/f/1.ts" => Ok(TS.to_vec()),
                other => Err(anyhow::anyhow!("no {other}")),
            };
            tx.send(answer).unwrap();
            rx
        });
        Stream::open("https://x.slack.com/f/all.m3u8", fetch).unwrap()
    }

    fn times(mut next: impl FnMut() -> Result<Option<Unit>>) -> Vec<f64> {
        let mut out = Vec::new();
        while let Some(unit) = next().unwrap() {
            assert!(!unit.data.is_empty());
            out.push(unit.at);
        }
        out
    }

    #[test]
    fn both_containers_give_the_same_pictures_and_sound() {
        let mut whole = Media::Whole(Whole::open(MP4.to_vec()).unwrap());
        let mut stream = Media::Stream(stream());
        for media in [&mut whole, &mut stream] {
            assert!(media.has_video() && media.sound().is_some());
            assert!((media.duration() - 3.0).abs() < 0.1, "{}", media.duration());
            let mut pictures = times(|| media.next_video());
            assert_eq!(pictures.len(), 45);
            pictures.sort_by(f64::total_cmp);
            assert!(pictures[0] < 0.2 && (pictures[44] - pictures[0] - 44.0 / 15.0).abs() < 0.01);
            let sound = times(|| media.next_audio());
            assert!((128..=132).contains(&sound.len()), "{}", sound.len());
            assert!(sound.windows(2).all(|pair| (pair[1] - pair[0] - 1024.0 / 44100.0).abs() < 0.002));
        }
    }

    #[test]
    fn seeking_lands_on_a_picture_that_stands_alone() {
        let mut whole = Media::Whole(Whole::open(MP4.to_vec()).unwrap());
        whole.seek(1.5);
        assert!((whole.next_video().unwrap().unwrap().at - 1.0).abs() < 0.15);
        let sound = whole.next_audio().unwrap().unwrap().at;
        assert!(sound <= 1.5 && sound > 1.4);
        whole.seek(0.0);
        assert!(whole.next_video().unwrap().unwrap().at < 0.2);
    }

    #[test]
    fn files_that_cannot_play_say_so() {
        assert!(Whole::open(b"not a film".to_vec()).is_err());
        assert!(Whole::open(Vec::new()).is_err());
        assert_eq!(demux(&[0x47; 400]).0.len(), 0);
        let cut = Whole::open(MP4[..MP4.len() - 2000].to_vec());
        assert!(cut.is_err() || times_until_error(cut.unwrap()));
    }

    fn times_until_error(mut whole: Whole) -> bool {
        loop {
            match whole.next_video() {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => return true,
            }
        }
        std::iter::from_fn(|| whole.next_audio().transpose()).any(|unit| unit.is_err())
    }
}
