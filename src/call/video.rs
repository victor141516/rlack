//! The videos of a huddle: people's cameras and the screens they share, from
//! the packets they come in to pictures.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{ColorImage, TextureHandle, TextureOptions};
use openh264::decoder::Decoder;
use webrtc::rtp::codecs::h264::H264Packet;
use webrtc::rtp::packet::Packet;
use webrtc::rtp::packetizer::Depacketizer;

use super::ink::Ink;
use super::signal::{Stream, VIDEO};

/// Someone's camera, or a screen they share.
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    /// Whose, in the meeting: the same person has another for their screen.
    pub attendee: String,
    pub user: String,
    pub screen: bool,
    /// Which of its qualities to ask for.
    pub stream: u32,
    pub feed: Feed,
    /// What is drawn over it, for a screen.
    pub ink: Option<Ink>,
}

impl Video {
    /// The attendee sharing it, as drawings name them.
    pub fn sharer(&self) -> &str {
        sharer(&self.attendee)
    }
}

fn sharer(attendee: &str) -> &str {
    attendee.strip_suffix(CONTENT).unwrap_or(attendee)
}

/// What an attendee sharing a screen has after their own id.
pub const CONTENT: &str = "#content";
/// With more cameras than this, each is small.
const LARGE: usize = 4;

/// The videos there are among what is sent in the meeting, but our own. Those
/// known keep their feed; `inks` has what is drawn, by who shares the screen.
pub fn videos(sources: &[Stream], own: &str, known: &[Video], inks: &mut HashMap<String, Ink>) -> Vec<Video> {
    // By attendee, only their newest group: another is left from a connection
    // they lost.
    let mut found: BTreeMap<&str, Vec<&Stream>> = BTreeMap::new();
    for source in sources {
        let attendee = source.attendee_id();
        if source.media_type() != VIDEO || sharer(attendee) == own {
            continue;
        }
        let streams = found.entry(attendee).or_default();
        match streams.first().map(|first| first.group_id()) {
            Some(group) if group > source.group_id() => continue,
            Some(group) if group < source.group_id() => streams.clear(),
            _ => {}
        }
        streams.push(source);
    }
    let cameras = found.keys().filter(|attendee| !attendee.ends_with(CONTENT)).count();
    let video = |(attendee, streams): (&str, Vec<&Stream>)| {
        let screen = attendee.ends_with(CONTENT);
        let quality = |stream: &&Stream| stream.max_bitrate_kbps();
        let chosen = if screen || cameras <= LARGE {
            streams.into_iter().max_by_key(quality)
        } else {
            streams.into_iter().min_by_key(quality)
        }?;
        let feed = known.iter().find(|video| video.attendee == attendee).map(|video| video.feed.clone());
        Some(Video {
            attendee: attendee.to_owned(),
            user: super::user(chosen.external_user_id())?.to_owned(),
            screen,
            stream: chosen.stream_id(),
            feed: feed.unwrap_or_default(),
            ink: screen.then(|| inks.entry(sharer(attendee).to_owned()).or_default().clone()),
        })
    };
    let mut videos: Vec<Video> = found.into_iter().filter_map(video).collect();
    videos.sort_by_key(|video| !video.screen);
    videos
}

/// Where a video's last picture waits for the interface.
#[derive(Clone, Default)]
pub struct Feed(Arc<Mutex<Shown>>);

#[derive(Default)]
struct Shown {
    fresh: Option<ColorImage>,
    texture: Option<TextureHandle>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Feed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Feed")
    }
}

impl Feed {
    pub fn put(&self, picture: ColorImage) {
        self.0.lock().expect("feed").fresh = Some(picture);
    }

    /// Forgets its picture: it isn't received any more.
    pub fn clear(&self) {
        *self.0.lock().expect("feed") = Shown::default();
    }

    /// The last picture; nothing until the first is here.
    pub fn picture(&self, ctx: &egui::Context) -> Option<TextureHandle> {
        let mut shown = self.0.lock().expect("feed");
        if let Some(picture) = shown.fresh.take() {
            match &mut shown.texture {
                Some(texture) => texture.set(picture, TextureOptions::LINEAR),
                None => shown.texture = Some(ctx.load_texture("huddle video", picture, TextureOptions::LINEAR)),
            }
        }
        shown.texture.clone()
    }
}

/// A packet missing is waited for this long: it is asked for again.
const LATE: Duration = Duration::from_millis(400);

/// Puts a video's packets in order and its pictures together.
#[derive(Default)]
struct Pictures {
    /// By their number, which goes on where the 16 bits of the packets' own
    /// start again.
    packets: BTreeMap<i64, Packet>,
    /// The number of the first packet of the next picture.
    next: Option<i64>,
    /// Since when a packet before others that are here is missing.
    missing: Option<Instant>,
    /// Something was lost: only a picture that needs no other will do.
    broken: bool,
}

impl Pictures {
    /// Takes a packet in, giving the pictures it completes.
    fn push(&mut self, packet: Packet, now: Instant) -> Vec<Vec<u8>> {
        let sequence = packet.header.sequence_number;
        let next = *self.next.get_or_insert_with(|| {
            self.broken = true;
            i64::from(sequence)
        });
        let number = next + i64::from(sequence.wrapping_sub(next as u16).cast_signed());
        if number >= next {
            self.packets.insert(number, packet);
        }
        let mut pictures = Vec::new();
        loop {
            while let Some(end) = self.end() {
                pictures.extend(self.take(end));
            }
            // The rest is a picture still coming, or one with a hole.
            let start = self.next.unwrap_or(number);
            let whole = self.packets.keys().zip(start..).all(|(at, expected)| *at == expected);
            if whole {
                self.missing = None;
                return pictures;
            }
            if now.duration_since(*self.missing.get_or_insert(now)) < LATE {
                return pictures;
            }
            // Never came: on from the first picture that starts after it.
            self.missing = None;
            self.broken = true;
            let hole = self.packets.keys().zip(start..).find(|(at, expected)| *at != expected).map(|(at, _)| *at);
            let Some(after) = hole else { return pictures };
            let time = self.packets[&after].header.timestamp;
            let fresh = self.packets.range(after..).find(|(_, packet)| packet.header.timestamp != time);
            let next = fresh.map_or_else(|| self.packets.keys().last().map_or(after, |last| last + 1), |(at, _)| *at);
            self.packets = self.packets.split_off(&next);
            self.next = Some(next);
        }
    }

    /// Where the next picture ends, if all of it is here.
    fn end(&self) -> Option<i64> {
        let start = self.next?;
        let mut whole = self.packets.iter().zip(start..).take_while(|((at, _), expected)| *at == expected);
        whole.find(|((_, packet), _)| packet.header.marker).map(|((at, _), _)| *at)
    }

    /// The picture up to `end`, as the decoder takes it.
    fn take(&mut self, end: i64) -> Option<Vec<u8>> {
        let rest = self.packets.split_off(&(end + 1));
        let packets = std::mem::replace(&mut self.packets, rest);
        self.next = Some(end + 1);
        let mut parts = H264Packet::default();
        let mut picture = Vec::new();
        for packet in packets.values().filter(|packet| !packet.payload.is_empty()) {
            match parts.depacketize(&packet.payload) {
                Ok(part) => picture.extend_from_slice(&part),
                Err(error) => {
                    log::debug!("huddle video: {error}");
                    self.broken = true;
                    return None;
                }
            }
        }
        if self.broken && !whole(&picture) {
            return None;
        }
        self.broken = false;
        (!picture.is_empty()).then_some(picture)
    }
}

/// Whether a picture needs no other before it: it has an IDR slice.
fn whole(picture: &[u8]) -> bool {
    picture.windows(4).any(|bytes| bytes[..3] == [0, 0, 1] && bytes[3] & 0x1f == 5)
}

/// Pictures waiting to be decoded; past these, some are skipped.
const WAITING: usize = 30;
/// How often a whole picture is asked for while one is needed.
const ASK: Duration = Duration::from_millis(500);

/// Receives a video's packets and has them decoded into its feed.
pub struct Watcher {
    pictures: Pictures,
    decoding: SyncSender<Vec<u8>>,
    /// The decoder can't go on without a whole picture.
    stuck: Arc<std::sync::atomic::AtomicBool>,
    asked: Option<Instant>,
}

impl Watcher {
    pub fn new(feed: Feed, ctx: egui::Context) -> anyhow::Result<Self> {
        let (decoding, waiting) = sync_channel(WAITING);
        let stuck = Arc::<std::sync::atomic::AtomicBool>::default();
        let decoder = Decoder::new()?;
        let flag = stuck.clone();
        std::thread::Builder::new()
            .name("huddle-video".to_owned())
            .spawn(move || decode(decoder, &waiting, &feed, &flag, &ctx))?;
        Ok(Self { pictures: Pictures::default(), decoding, stuck, asked: None })
    }

    /// Takes a packet in. Whether the sender has to be asked for a whole
    /// picture.
    pub fn see(&mut self, packet: Packet) -> bool {
        use std::sync::atomic::Ordering;
        let now = Instant::now();
        if self.stuck.swap(false, Ordering::Relaxed) {
            self.pictures.broken = true;
        }
        for picture in self.pictures.push(packet, now) {
            if let Err(TrySendError::Full(_)) = self.decoding.try_send(picture) {
                self.pictures.broken = true;
            }
        }
        let ask = self.pictures.broken && self.asked.is_none_or(|at| now.duration_since(at) > ASK);
        if ask {
            self.asked = Some(now);
        }
        ask
    }
}

fn decode(
    mut decoder: Decoder,
    waiting: &Receiver<Vec<u8>>,
    feed: &Feed,
    stuck: &std::sync::atomic::AtomicBool,
    ctx: &egui::Context,
) {
    while let Ok(picture) = waiting.recv() {
        match decoder.decode(&picture) {
            Ok(Some(picture)) => {
                feed.put(crate::media::image(&picture));
                ctx.request_repaint_of(super::window());
            }
            Ok(None) => {}
            Err(error) => {
                log::debug!("huddle video: {error}");
                stuck.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(sequence: u16, picture: u8, marker: bool, kind: u8) -> Packet {
        let mut packet = Packet::default();
        packet.header.sequence_number = sequence;
        packet.header.timestamp = u32::from(picture) * 3000;
        packet.header.marker = marker;
        packet.payload = vec![0x60 | kind, picture, 0xaa].into();
        packet
    }

    /// The picture each of `pictures` is.
    fn which(pictures: &[Vec<u8>]) -> Vec<u8> {
        pictures.iter().map(|picture| picture[5]).collect()
    }

    #[test]
    fn pictures_come_whole_and_in_order() {
        let now = Instant::now();
        let mut pictures = Pictures::default();
        // Past the last number, and back at the first; two swapped.
        assert!(pictures.push(packet(65534, 1, false, 5), now).is_empty());
        assert_eq!(which(&pictures.push(packet(65535, 1, true, 5), now)), [1]);
        assert!(pictures.push(packet(1, 2, true, 1), now).is_empty());
        let both = pictures.push(packet(0, 2, false, 1), now);
        assert_eq!(which(&both), [2]);
        assert_eq!(both[0].len(), 2 * 7, "both its packets");
        // One again, late.
        assert!(pictures.push(packet(0, 2, false, 1), now).is_empty());
        assert_eq!(which(&pictures.push(packet(2, 3, true, 1), now)), [3]);
    }

    #[test]
    fn a_lost_packet_waits_for_a_whole_picture() {
        let start = Instant::now();
        let mut pictures = Pictures::default();
        assert!(pictures.push(packet(10, 1, true, 1), start).is_empty(), "nothing to go on");
        assert!(pictures.broken);
        assert_eq!(which(&pictures.push(packet(11, 2, true, 5), start)), [2]);
        assert!(!pictures.broken);
        // 12 is lost.
        assert!(pictures.push(packet(13, 3, true, 1), start).is_empty());
        assert!(pictures.push(packet(14, 4, true, 1), start + LATE / 2).is_empty());
        assert!(pictures.push(packet(15, 5, true, 1), start + LATE).is_empty());
        assert!(pictures.broken);
        assert!(pictures.push(packet(16, 6, true, 1), start + LATE).is_empty());
        assert_eq!(which(&pictures.push(packet(17, 7, true, 5), start + LATE)), [7]);
        assert_eq!(which(&pictures.push(packet(18, 8, true, 1), start + LATE)), [8]);
    }

    fn stream(attendee: &str, group: u32, id: u32, kbps: u32) -> Stream {
        Stream {
            stream_id: Some(id),
            group_id: Some(group),
            max_bitrate_kbps: Some(kbps),
            attendee_id: Some(attendee.to_owned()),
            media_type: Some(VIDEO),
            external_user_id: Some(format!("T1-R1-U{}", attendee.split('#').next().unwrap_or_default())),
            ..Stream::default()
        }
    }

    #[test]
    fn each_video_is_asked_for_once_and_never_ours() {
        let sources = [
            stream("A", 3, 4, 300),
            stream("A", 3, 5, 1200),
            stream("A", 2, 3, 2000),
            stream("A#content", 6, 9, 800),
            stream("ME", 7, 10, 900),
            stream("ME#content", 8, 11, 900),
            Stream { media_type: Some(1), ..stream("B", 1, 1, 64) },
        ];
        let mut inks = HashMap::new();
        let found = videos(&sources, "ME", &[], &mut inks);
        let brief = |videos: &[Video]| -> Vec<(String, bool, u32)> {
            videos.iter().map(|video| (video.user.clone(), video.screen, video.stream)).collect()
        };
        assert_eq!(brief(&found), [("UA".to_owned(), true, 9), ("UA".to_owned(), false, 5)]);
        // Again, with the same feeds.
        assert_eq!(videos(&sources, "ME", &found, &mut inks), found);
        let many: Vec<Stream> = ["A", "B", "C", "D", "E"]
            .iter()
            .zip(1..)
            .flat_map(|(who, n)| [stream(who, n, n * 2, 300), stream(who, n, n * 2 + 1, 900)])
            .collect();
        assert!(videos(&many, "ME", &[], &mut inks).iter().all(|video| video.stream % 2 == 0), "small ones");
    }
}
