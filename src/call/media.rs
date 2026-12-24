//! The media connection of a huddle: one WebRTC audio track each way, the
//! videos asked for and the one shown, through Chime's relay.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::watch;
use webrtc::api::APIBuilder;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::dtls::extension::extension_use_srtp::SrtpProtectionProfile;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::media::Sample;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState as State;
use webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability, RTPCodecType,
};
use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection as Direction;
use webrtc::rtp_transceiver::{RTCPFeedback, RTCRtpTransceiver, RTCRtpTransceiverInit};
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_remote::TrackRemote;

use super::Room;
use super::show::{Kind, Way};
use super::signal::{Relay, Signal, SubscribeAck};
use super::sound::{FRAME_TIME, Listener, Speaker};
use super::video::{Feed, Video, Watcher};

/// By the section of the offer that asks for it, where each video goes.
type Feeds = Arc<Mutex<HashMap<String, Feed>>>;

pub struct Media {
    connection: Arc<RTCPeerConnection>,
    voice: Arc<TrackLocalStaticSample>,
    state: watch::Receiver<State>,
    /// The videos' sections, in the offer's order; those over and those of
    /// what we show carry the stream 0.
    sections: Vec<(Arc<RTCRtpTransceiver>, u32)>,
    feeds: Feeds,
    /// For what we show, its section once it has one, and whether it is on.
    pub way: Arc<Way>,
    shown: (Option<Arc<RTCRtpTransceiver>>, bool),
}

fn opus() -> RTCRtpCodecCapability {
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_OPUS.to_owned(),
        clock_rate: super::sound::RATE,
        channels: 2,
        sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
        rtcp_feedback: vec![RTCPFeedback { typ: "transport-cc".to_owned(), parameter: String::new() }],
    }
}

/// Constrained baseline, which is what our encoder makes; baseline, main and
/// high.
const PROFILES: [&str; 4] = ["42e01f", "42001f", "4d001f", "64001f"];

/// The only video Chime is told we take: all of Slack's apps can send it, and
/// do when someone needs it.
fn h264_of(profile: &str) -> RTCRtpCodecCapability {
    let feedback = |typ: &str, parameter: &str| RTCPFeedback { typ: typ.to_owned(), parameter: parameter.to_owned() };
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_H264.to_owned(),
        clock_rate: 90_000,
        channels: 0,
        sdp_fmtp_line: format!("level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={profile}"),
        rtcp_feedback: vec![feedback("transport-cc", ""), feedback("nack", ""), feedback("nack", "pli")],
    }
}

/// The video we send.
pub fn h264() -> RTCRtpCodecCapability {
    h264_of(PROFILES[0])
}

async fn connection(relay: Relay) -> Result<RTCPeerConnection> {
    let mut engine = MediaEngine::default();
    let codec = RTCRtpCodecParameters { capability: opus(), payload_type: 111, ..Default::default() };
    engine.register_codec(codec, RTPCodecType::Audio)?;
    for (profile, payload_type) in PROFILES.into_iter().zip(102..) {
        let codec = RTCRtpCodecParameters { capability: h264_of(profile), payload_type, ..Default::default() };
        engine.register_codec(codec, RTPCodecType::Video)?;
    }
    for uri in [
        "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
        "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
    ] {
        for kind in [RTPCodecType::Audio, RTPCodecType::Video] {
            let extension = RTCRtpHeaderExtensionCapability { uri: uri.to_owned() };
            engine.register_header_extension(extension, kind, None)?;
        }
    }
    let registry = register_default_interceptors(Registry::new(), &mut engine)?;
    let mut settings = SettingEngine::default();
    // The first Slack's app offers. Chime takes others too, but then can't
    // read what this library sends.
    settings.set_srtp_protection_profiles(vec![SrtpProtectionProfile::Srtp_Aes128_Cm_Hmac_Sha1_80]);
    // Over UDP: the library has no TURN over TLS, and waits for it in vain.
    let urls: Vec<String> =
        relay.uris.iter().filter(|uri| uri.starts_with("turn:") && !uri.contains("transport=tcp")).cloned().collect();
    if urls.is_empty() {
        bail!("no media server to go through");
    }
    let server =
        RTCIceServer { urls, username: relay.username().to_owned(), credential: relay.password().to_owned() };
    let configuration = RTCConfiguration {
        ice_servers: vec![server],
        // The addresses of this computer lead nowhere for Chime.
        ice_transport_policy: RTCIceTransportPolicy::Relay,
        ..Default::default()
    };
    let api = APIBuilder::new()
        .with_media_engine(engine)
        .with_interceptor_registry(registry)
        .with_setting_engine(settings)
        .build();
    Ok(api.new_peer_connection(configuration).await?)
}

/// Plays someone's voice for as long as it comes.
async fn listen(track: Arc<TrackRemote>, speaker: Arc<Speaker>) {
    let mut listener = match Listener::new() {
        Ok(listener) => listener,
        Err(error) => return log::error!("huddle: {error:#}"),
    };
    while let Ok((packet, _)) = track.read_rtp().await {
        if !packet.payload.is_empty() {
            listener.hear(packet.header.sequence_number, &packet.payload, &speaker);
        }
    }
}

/// Shows someone's video in `feed` for as long as it comes.
async fn look(track: Arc<TrackRemote>, connection: std::sync::Weak<RTCPeerConnection>, feed: Feed, ctx: egui::Context) {
    let mut watcher = match Watcher::new(feed, ctx) {
        Ok(watcher) => watcher,
        Err(error) => return log::error!("huddle video: {error:#}"),
    };
    while let Ok((packet, _)) = track.read_rtp().await {
        if watcher.see(packet) {
            let Some(connection) = connection.upgrade() else {
                return;
            };
            let ask = PictureLossIndication { sender_ssrc: 0, media_ssrc: track.ssrc() };
            if let Err(error) = connection.write_rtcp(&[Box::new(ask)]).await {
                log::debug!("huddle video: {error}");
            }
        }
    }
}

impl Media {
    /// Connects to the meeting `signal` has joined; what the others say goes
    /// to `speaker`, if there is one.
    pub async fn connect(
        room: &Room,
        signal: &mut Signal,
        relay: Relay,
        muted: bool,
        speaker: Option<Arc<Speaker>>,
        shows: Kind,
        ctx: egui::Context,
    ) -> Result<Self> {
        let connection = Arc::new(connection(relay).await?);
        let (changed, state) = watch::channel(State::New);
        connection.on_peer_connection_state_change(Box::new(move |state| {
            let _ = changed.send(state);
            Box::pin(async {})
        }));
        let feeds = Feeds::default();
        let (here, places) = (Arc::downgrade(&connection), feeds.clone());
        connection.on_track(Box::new(move |track, _, transceiver| {
            if track.kind() == RTPCodecType::Audio {
                if let Some(speaker) = &speaker {
                    tokio::spawn(listen(track, speaker.clone()));
                }
            } else {
                let section = transceiver.mid().unwrap_or_default();
                if let Some(feed) = places.lock().expect("feeds").get(section.as_str()) {
                    tokio::spawn(look(track, here.clone(), feed.clone(), ctx.clone()));
                }
            }
            Box::pin(async {})
        }));
        let media = Self {
            voice: Arc::new(TrackLocalStaticSample::new(opus(), "voice".to_owned(), "rlack".to_owned())),
            connection,
            state,
            sections: Vec::new(),
            feeds,
            way: Way::new(shows),
            shown: (None, false),
        };
        if let Err(error) = media.negotiate(room, signal, muted).await {
            media.close().await;
            return Err(error);
        }
        Ok(media)
    }

    async fn negotiate(&self, room: &Room, signal: &mut Signal, muted: bool) -> Result<()> {
        let sender = self.connection.add_track(self.voice.clone()).await?;
        // Reports on how it arrives have to be read for them to be handled.
        tokio::spawn(async move { while sender.read_rtcp().await.is_ok() {} });
        let offer = self.connection.create_offer(None).await?;
        let mut gathered = self.connection.gathering_complete_promise().await;
        self.connection.set_local_description(offer).await?;
        // The offer goes whole, with where to reach us.
        let _ = tokio::time::timeout(Duration::from_secs(10), gathered.recv()).await;
        let offer = self.connection.local_description().await.context("no offer")?;
        if !offer.sdp.contains("a=candidate") {
            bail!("the huddle's media servers can't be reached (UDP port 3478 may be blocked)");
        }
        signal.subscribe(room, offer.sdp, vec![0], None, muted).await?;
        let answer = loop {
            if let Some(answer) = signal.next().await?.subscribe_ack {
                break answer;
            }
        };
        self.answer(answer).await?;
        let mut state = self.state.clone();
        let connected = state.wait_for(|state| matches!(state, State::Connected | State::Failed | State::Closed));
        match tokio::time::timeout(Duration::from_secs(15), connected).await {
            Ok(Ok(state)) if *state == State::Connected => Ok(()),
            _ => bail!("the huddle's media didn't connect"),
        }
    }

    /// Whether these videos aren't the ones asked for, or what we show is to
    /// be turned on or off.
    pub fn differ(&self, videos: &[Video], show: bool) -> bool {
        let asked = || self.sections.iter().map(|(_, stream)| *stream).filter(|stream| *stream != 0);
        asked().count() != videos.len()
            || !videos.iter().all(|video| asked().any(|stream| stream == video.stream))
            || self.shown.1 != show
    }

    /// Asks for these videos and no others, and to `show` ours or not. The
    /// answer is still to come.
    pub async fn ask(
        &mut self,
        room: &Room,
        signal: &mut Signal,
        videos: &[Video],
        show: bool,
        muted: bool,
    ) -> Result<()> {
        if self.shown.1 != show {
            let direction = if show { Direction::Sendonly } else { Direction::Inactive };
            // Always the same section: the server takes no other.
            if let Some(section) = &self.shown.0 {
                section.set_direction(direction).await;
            } else {
                let init = RTCRtpTransceiverInit { direction, send_encodings: Vec::new() };
                let section = self.connection.add_transceiver_from_track(self.way.track.clone(), Some(init)).await?;
                self.way.follow(section.sender().await);
                self.sections.push((section.clone(), 0));
                self.shown.0 = Some(section);
            }
            self.shown.1 = show;
        }
        for (section, stream) in &mut self.sections {
            if *stream != 0 && !videos.iter().any(|video| video.stream == *stream) {
                section.stop().await?;
                *stream = 0;
            }
        }
        let mut fresh = Vec::new();
        for video in videos {
            if self.sections.iter().any(|(_, stream)| *stream == video.stream) {
                continue;
            }
            let init = RTCRtpTransceiverInit { direction: Direction::Recvonly, send_encodings: Vec::new() };
            let section = self.connection.add_transceiver_from_kind(RTPCodecType::Video, Some(init)).await?;
            self.sections.push((section.clone(), video.stream));
            fresh.push((section, video.feed.clone()));
        }
        let offer = self.connection.create_offer(None).await?;
        self.connection.set_local_description(offer).await?;
        for (section, feed) in fresh {
            let name = section.mid().context("a video without a section")?;
            self.feeds.lock().expect("feeds").insert(name.to_string(), feed);
        }
        let offer = self.connection.local_description().await.context("no offer")?;
        let streams = self.sections.iter().map(|(_, stream)| *stream).collect();
        signal.subscribe(room, offer.sdp, streams, show.then_some(self.way.kind), muted).await
    }

    /// Takes the answer to what was last asked for.
    pub async fn answer(&self, answer: SubscribeAck) -> Result<()> {
        let answer = answer.sdp_answer.context("no answer to the offer")?;
        Ok(self.connection.set_remote_description(RTCSessionDescription::answer(answer)?).await?)
    }

    /// Sends a frame of our voice.
    pub async fn say(&self, frame: Vec<u8>) -> Result<()> {
        let sample = Sample { data: frame.into(), duration: FRAME_TIME, ..Default::default() };
        Ok(self.voice.write_sample(&sample).await?)
    }

    /// Waits for the connection to be lost for good.
    pub async fn lost(&self) {
        let mut state = self.state.clone();
        let _ = state.wait_for(|state| matches!(state, State::Failed | State::Closed)).await;
    }

    pub async fn close(&self) {
        if let Err(error) = self.connection.close().await {
            log::warn!("huddle: {error}");
        }
    }
}
