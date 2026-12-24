//! Showing the others our camera or our screen: its pictures are made as
//! large as they are sent, encoded and cut into packets.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, RateControlMode, UsageType};
use openh264::formats::{BgraSliceU8, YUVBuffer, YUVSource as _};
use openh264::{OpenH264API, Timestamp};
use tokio::sync::{mpsc, watch};
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtcp::receiver_report::ReceiverReport;
use webrtc::rtp::codecs::h264::H264Payloader;
use webrtc::rtp::packetizer::{Packetizer as _, new_packetizer};
use webrtc::rtp::sequence::new_random_sequencer;
use webrtc::rtp_transceiver::rtp_sender::RTCRtpSender;
use webrtc::track::track_local::TrackLocalWriter as _;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;

use super::video::Feed;
use crate::capture::{self, Next, Outlet, Scaler};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Camera,
    Screen,
}

impl Kind {
    /// The most pixels it is sent with, across and down.
    fn largest(self) -> (usize, usize) {
        match self {
            Self::Camera => (960, 540),
            Self::Screen => (1920, 1200),
        }
    }

    /// Kilobits a second, when nothing is lost on the way.
    pub const fn kbps(self) -> u32 {
        match self {
            Self::Camera => 900,
            Self::Screen => 2500,
        }
    }
}

/// The way out of a connection for a video: one after another, as the server
/// takes them all for the same.
pub struct Way {
    pub kind: Kind,
    pub track: Arc<TrackLocalStaticRTP>,
    encoded: mpsc::UnboundedSender<Encoded>,
    kbps: AtomicU32,
    /// Someone needs a whole picture: they have just come, or lost some.
    whole: AtomicBool,
}

/// Our camera or our screen being shown, until dropped.
pub struct Show {
    over: Arc<AtomicBool>,
    ended: watch::Receiver<Option<Result<(), String>>>,
    /// Keeps the capture going.
    _source: Box<dyn Send>,
}

impl Way {
    pub fn new(kind: Kind) -> Arc<Self> {
        let (encoded, sending) = mpsc::unbounded_channel();
        let codec = super::media::h264();
        let track = Arc::new(TrackLocalStaticRTP::new(codec, "video".to_owned(), "rlack".to_owned()));
        tokio::spawn(send(track.clone(), sending));
        Arc::new(Self { kind, track, encoded, kbps: AtomicU32::new(kind.kbps()), whole: AtomicBool::new(false) })
    }

    /// Follows how it arrives: whoever needs a whole picture gets one, and
    /// what doesn't fit is made to.
    pub fn follow(self: &Arc<Self>, sender: Arc<RTCRtpSender>) {
        let (way, most) = (self.clone(), self.kind.kbps());
        tokio::spawn(async move {
            let mut changed = Instant::now();
            while let Ok((packets, _)) = sender.read_rtcp().await {
                for packet in packets {
                    let packet = packet.as_any();
                    if packet.is::<PictureLossIndication>() || packet.is::<FullIntraRequest>() {
                        way.whole.store(true, Ordering::Relaxed);
                    }
                    let lost = packet
                        .downcast_ref::<ReceiverReport>()
                        .and_then(|report| report.reports.iter().map(|report| report.fraction_lost).max());
                    if let Some(lost) = lost
                        && changed.elapsed() > Duration::from_secs(3)
                    {
                        let now = way.kbps.load(Ordering::Relaxed);
                        let next = fit(now, f32::from(lost) / 256.0, most);
                        if next != now {
                            log::debug!("huddle: {next} kbps, {lost}/256 lost");
                            way.kbps.store(next, Ordering::Relaxed);
                            changed = Instant::now();
                        }
                    }
                }
            }
        });
    }

}

impl Show {
    /// Shows the pictures `source` leaves in `outlet` through `way`, and
    /// leaves them in `feed` too for us to see.
    pub fn start(
        way: Arc<Way>,
        source: Box<dyn Send>,
        outlet: Outlet,
        feed: Option<Feed>,
        ctx: egui::Context,
    ) -> Result<Self> {
        let (end, ended) = watch::channel(None);
        let over = Arc::<AtomicBool>::default();
        let flag = over.clone();
        std::thread::Builder::new().name("huddle-show".to_owned()).spawn(move || {
            let how = encode(&way, &outlet, &flag, feed.as_ref(), &ctx);
            let _ = end.send(Some(how.unwrap_or_else(|error| Err(format!("{error:#}")))));
        })?;
        Ok(Self { over, ended, _source: source })
    }

    /// Waits for what was shown to be gone: a window closed, a camera
    /// unplugged.
    pub fn ended(&self) -> impl Future<Output = Result<(), String>> + use<> {
        let mut ended = self.ended.clone();
        async move {
            let how = ended.wait_for(Option::is_some).await;
            how.map_or(Ok(()), |how| how.clone().unwrap_or(Ok(())))
        }
    }
}

impl Drop for Show {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
    }
}

/// The kilobits a second that fit, going by the share lost with `now`.
fn fit(now: u32, lost: f32, most: u32) -> u32 {
    let next = if lost > 0.1 {
        now as f32 * (1.0 - lost / 2.0)
    } else if lost < 0.02 {
        now as f32 * 1.15
    } else {
        return now;
    };
    (next as u32).clamp(most / 8, most)
}

/// How soon a whole picture can follow another.
const APART: Duration = Duration::from_millis(500);
/// A picture that doesn't change is sent again this often: it gets sharper,
/// and nobody takes us for gone.
const STILL: Duration = Duration::from_secs(1);

type Encoded = (Vec<u8>, Instant);

/// Encodes what comes out of `outlet` until it is over. How it ended.
fn encode(
    way: &Way,
    outlet: &Outlet,
    over: &AtomicBool,
    feed: Option<&Feed>,
    ctx: &egui::Context,
) -> Result<Result<(), String>> {
    let kind = way.kind;
    let step = Duration::from_secs(1) / capture::RATE;
    let mut scaler = Scaler::default();
    let mut picture: Option<YUVBuffer> = None;
    let mut encoder: Option<(Encoder, u32, (usize, usize))> = None;
    let start = Instant::now();
    let (mut sent, mut whole) = (None::<Instant>, None::<Instant>);
    loop {
        let began = Instant::now();
        if over.load(Ordering::Relaxed) {
            return Ok(Ok(()));
        }
        let fresh = match outlet.next(step) {
            Next::Over(how) => return Ok(how),
            Next::Same => false,
            Next::Picture(shot) => {
                let (small, size) = scaler.scale(&shot, kind.largest())?;
                if let Some(feed) = feed {
                    feed.put(capture::image(small, size));
                    ctx.request_repaint_of(super::window());
                }
                let source = BgraSliceU8::new(small, size);
                match &mut picture {
                    Some(picture) if picture.dimensions() == size => picture.read_bgra8(source),
                    _ => picture = Some(YUVBuffer::from_bgra8_source(source)),
                }
                outlet.reuse(shot);
                true
            }
        };
        let Some(picture) = &picture else { continue };
        let needed = way.whole.load(Ordering::Relaxed) && whole.is_none_or(|at| at.elapsed() > APART);
        if !fresh && !needed && sent.is_some_and(|at| at.elapsed() < STILL) {
            continue;
        }
        let kbps = way.kbps.load(Ordering::Relaxed);
        let size = picture.dimensions();
        if encoder.as_ref().is_none_or(|(_, known, of)| (*known, *of) != (kbps, size)) {
            encoder = Some((new_encoder(kind, kbps)?, kbps, size));
            whole = Some(began);
        } else if needed {
            whole = Some(began);
        }
        let (encoder, ..) = encoder.as_mut().context("no encoder")?;
        if needed {
            way.whole.store(false, Ordering::Relaxed);
            encoder.force_intra_frame();
        }
        // It goes by the time to share out the bits, and skips what is too
        // much for them.
        let time = Timestamp::from_millis(start.elapsed().as_millis() as u64);
        let data = encoder.encode_at(picture, time)?.to_vec();
        if !data.is_empty() {
            sent = Some(began);
            if way.encoded.send((data, began)).is_err() {
                return Ok(Ok(()));
            }
        }
        std::thread::sleep(step.saturating_sub(began.elapsed()));
    }
}

fn new_encoder(kind: Kind, kbps: u32) -> Result<Encoder> {
    let usage = match kind {
        Kind::Camera => UsageType::CameraVideoRealTime,
        Kind::Screen => UsageType::ScreenContentRealTime,
    };
    let config = EncoderConfig::new()
        .usage_type(usage)
        .rate_control_mode(RateControlMode::Bitrate)
        .bitrate(BitRate::from_bps(kbps * 1000))
        .max_frame_rate(FrameRate::from_hz(capture::RATE as f32));
    Ok(Encoder::with_api_config(OpenH264API::from_source(), config)?)
}

/// Sends the encoded pictures, each marked with when it was taken.
async fn send(track: Arc<TrackLocalStaticRTP>, mut encoded: mpsc::UnboundedReceiver<Encoded>) {
    let sequence = Box::new(new_random_sequencer());
    let mut packets = new_packetizer(1200, 0, 0, Box::<H264Payloader>::default(), sequence, 90_000);
    let start = Instant::now();
    while let Some((data, at)) = encoded.recv().await {
        // Its own count of time takes pictures to be equally apart.
        let time = (at.saturating_duration_since(start).as_micros() * 9 / 100) as u32;
        let cut = match packets.packetize(&data.into(), 0) {
            Ok(cut) => cut,
            Err(error) => {
                log::debug!("huddle: {error}");
                continue;
            }
        };
        for mut packet in cut {
            packet.header.timestamp = time;
            if let Err(error) = track.write_rtp(&packet).await {
                log::debug!("huddle: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openh264::decoder::Decoder;

    #[test]
    fn less_is_sent_while_it_gets_lost() {
        assert_eq!(fit(2000, 0.5, 2500), 1500);
        assert_eq!(fit(2000, 0.05, 2500), 2000);
        assert_eq!(fit(2000, 0.0, 2500), 2300);
        assert_eq!(fit(2400, 0.0, 2500), 2500);
        assert_eq!(fit(320, 1.0, 2500), 312);
    }

    /// A picture half blue, half red, of this size.
    fn halves(width: usize, height: usize) -> Vec<u8> {
        let pixel = |at: usize| if at % width < width / 2 { [255, 0, 0, 0] } else { [0, 0, 255, 0] };
        (0..width * height).flat_map(pixel).collect()
    }

    #[test]
    fn movement_fits_without_stopping() {
        let (width, height) = (960, 540);
        let mut encoder = new_encoder(Kind::Camera, 900).unwrap();
        let (mut sent, mut bytes) = (0, 0);
        for at in 0..45 {
            // Stripes that move, five pixels each time.
            let shade = |pixel: usize| if (pixel % width + at * 5) % 80 < 40 { [200; 4] } else { [30; 4] };
            let bgra: Vec<u8> = (0..width * height).flat_map(shade).collect();
            let picture = YUVBuffer::from_bgra8_source(BgraSliceU8::new(&bgra, (width, height)));
            let time = Timestamp::from_millis(at as u64 * 1000 / 15);
            let data = encoder.encode_at(&picture, time).unwrap().to_vec();
            sent += usize::from(!data.is_empty());
            bytes += data.len();
        }
        assert!(sent >= 40, "{sent} of 45");
        assert!(bytes * 8 / 3 < 1_200_000, "{bytes} in three seconds");
    }

    #[test]
    fn what_is_shown_can_be_seen() {
        let (encoded, mut sending) = mpsc::unbounded_channel();
        let way = Way {
            kind: Kind::Camera,
            track: Arc::new(TrackLocalStaticRTP::new(super::super::media::h264(), String::new(), String::new())),
            encoded,
            kbps: AtomicU32::new(900),
            whole: AtomicBool::new(false),
        };
        let outlet = Outlet::default();
        outlet.put(1280, 1280 * 4, &halves(1280, 720), false);
        let ctx = egui::Context::default();
        std::thread::scope(|scope| {
            let run = scope.spawn(|| encode(&way, &outlet, &AtomicBool::new(false), None, &ctx).unwrap());
            let (first, _) = sending.blocking_recv().unwrap();
            let mut decoder = Decoder::new().unwrap();
            let picture = decoder.decode(&first).unwrap().expect("whole from the first");
            let seen = crate::media::image(&picture);
            assert_eq!(seen.resolution(), [960, 540]);
            let (left, right) = (seen[(100, 270)], seen[(860, 270)]);
            assert!(left.b() > 200 && left.r() < 60, "{left:?}");
            assert!(right.r() > 200 && right.b() < 60, "{right:?}");
            // Asked for a whole one, with nothing new to see.
            std::thread::sleep(APART);
            way.whole.store(true, Ordering::Relaxed);
            let (again, _) = sending.blocking_recv().unwrap();
            assert!(Decoder::new().unwrap().decode(&again).unwrap().is_some());
            outlet.finish(Err("unplugged".to_owned()));
            assert_eq!(run.join().unwrap(), Err("unplugged".to_owned()));
        });
    }
}
