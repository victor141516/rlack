//! The media connection of a huddle: one WebRTC audio track each way,
//! through Chime's relay.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::watch;
use webrtc::api::APIBuilder;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MIME_TYPE_OPUS, MediaEngine};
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
use webrtc::rtp_transceiver::RTCPFeedback;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability, RTPCodecType,
};
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;

use super::Room;
use super::signal::{Relay, Signal};
use super::sound::{FRAME_TIME, Listener, Speaker};

pub struct Media {
    connection: Arc<RTCPeerConnection>,
    voice: Arc<TrackLocalStaticSample>,
    state: watch::Receiver<State>,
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

async fn connection(relay: Relay) -> Result<RTCPeerConnection> {
    let mut engine = MediaEngine::default();
    let codec = RTCRtpCodecParameters { capability: opus(), payload_type: 111, ..Default::default() };
    engine.register_codec(codec, RTPCodecType::Audio)?;
    for uri in [
        "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
        "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
    ] {
        let extension = RTCRtpHeaderExtensionCapability { uri: uri.to_owned() };
        engine.register_header_extension(extension, RTPCodecType::Audio, None)?;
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

impl Media {
    /// Connects to the meeting `signal` has joined; what the others say goes
    /// to `speaker`.
    pub async fn connect(
        room: &Room,
        signal: &mut Signal,
        relay: Relay,
        muted: bool,
        speaker: Arc<Speaker>,
    ) -> Result<Self> {
        let connection = Arc::new(connection(relay).await?);
        let (changed, state) = watch::channel(State::New);
        connection.on_peer_connection_state_change(Box::new(move |state| {
            let _ = changed.send(state);
            Box::pin(async {})
        }));
        connection.on_track(Box::new(move |track, _, _| {
            let speaker = speaker.clone();
            tokio::spawn(async move {
                let mut listener = match Listener::new() {
                    Ok(listener) => listener,
                    Err(error) => return log::error!("huddle: {error:#}"),
                };
                while let Ok((packet, _)) = track.read_rtp().await {
                    if !packet.payload.is_empty() {
                        listener.hear(packet.header.sequence_number, &packet.payload, &speaker);
                    }
                }
            });
            Box::pin(async {})
        }));
        let media = Self {
            voice: Arc::new(TrackLocalStaticSample::new(opus(), "voice".to_owned(), "rlack".to_owned())),
            connection,
            state,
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
        let answer = signal.subscribe(room, offer.sdp, muted).await?;
        self.connection.set_remote_description(RTCSessionDescription::answer(answer)?).await?;
        let mut state = self.state.clone();
        let connected = state.wait_for(|state| matches!(state, State::Connected | State::Failed | State::Closed));
        match tokio::time::timeout(Duration::from_secs(15), connected).await {
            Ok(Ok(state)) if *state == State::Connected => Ok(()),
            _ => bail!("the huddle's media didn't connect"),
        }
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
