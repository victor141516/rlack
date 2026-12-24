//! The control socket of an Amazon Chime meeting, which is what a huddle is:
//! joining, handing over the media offer, and who is there, muted or talking.
//! Each message is a type byte and a protobuf; these are the parts of
//! amazon-chime-sdk-js's schema that a voice call needs, as worked out by
//! slaq (github.com/DangerBlack/slaq, docs/huddle-protocol.md).

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::Room;
use super::show::Kind;

/// `FRAME_TYPE_RTC`, before every message.
const RTC: u8 = 5;

mod kind {
    pub const JOIN: i32 = 1;
    pub const JOIN_ACK: i32 = 2;
    pub const SUBSCRIBE: i32 = 3;
    pub const LEAVE: i32 = 9;
    pub const AUDIO_CONTROL: i32 = 16;
    pub const PING_PONG: i32 = 19;
    pub const DATA: i32 = 22;
}

const PING: i32 = 1;
const PONG: i32 = 2;

#[derive(Clone, PartialEq, prost::Message)]
pub struct Frame {
    #[prost(uint64, required, tag = "1")]
    timestamp_ms: u64,
    #[prost(int32, required, tag = "2")]
    kind: i32,
    #[prost(message, optional, tag = "3")]
    error: Option<Failure>,
    #[prost(message, optional, tag = "4")]
    join: Option<Join>,
    #[prost(message, optional, tag = "5")]
    join_ack: Option<JoinAck>,
    #[prost(message, optional, tag = "6")]
    subscribe: Option<Subscribe>,
    #[prost(message, optional, tag = "7")]
    pub subscribe_ack: Option<SubscribeAck>,
    #[prost(message, optional, tag = "8")]
    index: Option<Index>,
    #[prost(message, optional, tag = "11")]
    leave: Option<Leave>,
    #[prost(message, optional, tag = "17")]
    audio_control: Option<AudioControl>,
    #[prost(message, optional, tag = "18")]
    pub volumes: Option<Volumes>,
    #[prost(message, optional, tag = "19")]
    pub voices: Option<Voices>,
    #[prost(message, optional, tag = "20")]
    ping_pong: Option<PingPong>,
    #[prost(message, optional, tag = "23")]
    pub data: Option<DataMessages>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Failure {
    #[prost(uint32, optional, tag = "1")]
    status: Option<u32>,
    #[prost(string, optional, tag = "2")]
    description: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Join {
    #[prost(uint32, optional, tag = "1")]
    protocol_version: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    flags: Option<u32>,
    #[prost(message, optional, tag = "4")]
    client: Option<ClientDetails>,
    #[prost(uint64, optional, tag = "6")]
    audio_session_id: Option<u64>,
    #[prost(bool, optional, tag = "7")]
    wants_compressed_sdp: Option<bool>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ClientDetails {
    #[prost(string, optional, tag = "1")]
    app_name: Option<String>,
    #[prost(string, optional, tag = "2")]
    app_version: Option<String>,
    #[prost(string, optional, tag = "7")]
    client_source: Option<String>,
    #[prost(string, optional, tag = "8")]
    chime_sdk_version: Option<String>,
    #[prost(string, optional, tag = "10")]
    os_name: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct JoinAck {
    #[prost(message, optional, tag = "1")]
    relay: Option<Relay>,
}

/// The TURN servers the media goes through.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Relay {
    #[prost(string, optional, tag = "1")]
    pub username: Option<String>,
    #[prost(string, optional, tag = "2")]
    pub password: Option<String>,
    #[prost(string, repeated, tag = "4")]
    pub uris: Vec<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Subscribe {
    #[prost(int32, optional, tag = "1")]
    duplex: Option<i32>,
    #[prost(message, repeated, tag = "2")]
    send_streams: Vec<Stream>,
    #[prost(uint32, repeated, packed = "false", tag = "3")]
    receive_stream_ids: Vec<u32>,
    #[prost(string, optional, tag = "4")]
    sdp_offer: Option<String>,
    #[prost(string, optional, tag = "5")]
    audio_host: Option<String>,
    #[prost(bool, optional, tag = "6")]
    audio_checkin: Option<bool>,
    #[prost(bool, optional, tag = "7")]
    audio_muted: Option<bool>,
}

/// Everything sent in the meeting, whole each time it changes.
#[derive(Clone, PartialEq, prost::Message)]
struct Index {
    #[prost(message, repeated, tag = "2")]
    sources: Vec<Stream>,
}

/// `Stream::media_type`.
pub const VIDEO: i32 = 2;

#[derive(Clone, PartialEq, prost::Message)]
pub struct Stream {
    #[prost(uint32, optional, tag = "1")]
    pub stream_id: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    pub framerate: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    pub max_bitrate_kbps: Option<u32>,
    #[prost(string, optional, tag = "4")]
    pub track_label: Option<String>,
    /// The same picture at other qualities has the same group.
    #[prost(uint32, optional, tag = "6")]
    pub group_id: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    pub avg_bitrate_bps: Option<u32>,
    #[prost(string, optional, tag = "8")]
    pub attendee_id: Option<String>,
    #[prost(int32, optional, tag = "9")]
    pub media_type: Option<i32>,
    /// `<team>-<room>-<user>`.
    #[prost(string, optional, tag = "10")]
    pub external_user_id: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SubscribeAck {
    #[prost(string, optional, tag = "3")]
    pub sdp_answer: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Leave {}

#[derive(Clone, PartialEq, prost::Message)]
struct AudioControl {
    #[prost(bool, optional, tag = "1")]
    muted: Option<bool>,
}

/// How loud each voice is, several times a second.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Volumes {
    #[prost(message, repeated, tag = "1")]
    pub states: Vec<Volume>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Volume {
    #[prost(uint32, optional, tag = "1")]
    pub stream: Option<u32>,
    /// In decibels under the loudest there is.
    #[prost(uint32, optional, tag = "2")]
    pub volume: Option<u32>,
}

/// Whose each voice is. Only what changed: a person the first time, then
/// whether they are muted.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Voices {
    #[prost(message, repeated, tag = "1")]
    pub streams: Vec<Voice>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Voice {
    #[prost(uint32, optional, tag = "1")]
    pub stream: Option<u32>,
    #[prost(string, optional, tag = "2")]
    pub attendee_id: Option<String>,
    #[prost(bool, optional, tag = "3")]
    pub muted: Option<bool>,
    /// `<team>-<room>-<user>`.
    #[prost(string, optional, tag = "4")]
    pub external_user_id: Option<String>,
    #[prost(bool, optional, tag = "5")]
    pub dropped: Option<bool>,
}

/// What the apps of those in the meeting tell each other.
#[derive(Clone, PartialEq, prost::Message)]
pub struct DataMessages {
    #[prost(message, repeated, tag = "1")]
    pub messages: Vec<DataMessage>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct DataMessage {
    #[prost(string, optional, tag = "1")]
    pub topic: Option<String>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub data: Option<Vec<u8>>,
    #[prost(string, optional, tag = "4")]
    pub sender: Option<String>,
    /// `<team>-<room>-<user>`.
    #[prost(string, optional, tag = "6")]
    pub sender_user: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct PingPong {
    #[prost(int32, required, tag = "1")]
    kind: i32,
    #[prost(uint32, required, tag = "2")]
    id: u32,
}

pub struct Signal {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pings: u32,
    /// What is sent in the meeting now, as last told.
    pub sources: Vec<Stream>,
}

impl Signal {
    pub async fn connect(room: &Room) -> Result<Self> {
        let url = format!(
            "{}?X-Chime-Control-Protocol-Version=3&X-Amzn-Chime-Send-Close-On-Error=1",
            room.signaling_url
        );
        let mut request = url.into_client_request()?;
        // The token goes as a subprotocol.
        let protocols = HeaderValue::from_str(&format!("_aws_wt_session,{}", room.token))?;
        request.headers_mut().insert("Sec-WebSocket-Protocol", protocols);
        let (socket, _) = tokio_tungstenite::connect_async(request).await.context("the huddle's server")?;
        Ok(Self { socket, pings: 0, sources: Vec::new() })
    }

    async fn send(&mut self, frame: Frame) -> Result<()> {
        let timestamp_ms = chrono::Utc::now().timestamp_millis().unsigned_abs();
        let frame = Frame { timestamp_ms, ..frame };
        let mut data = Vec::with_capacity(frame.encoded_len() + 1);
        data.push(RTC);
        frame.encode(&mut data)?;
        self.socket.send(Message::Binary(data.into())).await?;
        Ok(())
    }

    /// The next message, the server's pings answered. Fails when the
    /// connection ends.
    pub async fn next(&mut self) -> Result<Frame> {
        loop {
            let message = self.socket.next().await.context("the connection ended")??;
            let data = match message {
                Message::Binary(data) => data,
                Message::Close(close) => {
                    bail!("the server ended it: {}", close.map(|close| close.to_string()).unwrap_or_default())
                }
                _ => continue,
            };
            let Some((_, body)) = data.split_first() else {
                continue;
            };
            let mut frame = Frame::decode(body)?;
            if let Some(index) = frame.index.take() {
                self.sources = index.sources;
            }
            if let Some(error) = &frame.error {
                bail!("{} {}", error.status(), error.description());
            }
            match &frame.ping_pong {
                Some(ping) if ping.kind == PING => self.ping_pong(PONG, ping.id).await?,
                Some(_) => {}
                None => return Ok(frame),
            }
        }
    }

    async fn ping_pong(&mut self, kind: i32, id: u32) -> Result<()> {
        let ping_pong = Some(PingPong { kind, id });
        self.send(Frame { kind: kind::PING_PONG, ping_pong, ..Frame::default() }).await
    }

    /// Keeps the connection up: every ten seconds.
    pub async fn ping(&mut self) -> Result<()> {
        self.pings += 1;
        self.ping_pong(PING, self.pings).await
    }

    /// Enters the meeting, for the servers its media goes through.
    pub async fn join(&mut self) -> Result<Relay> {
        let join = Join {
            protocol_version: Some(2),
            // `HAS_STREAM_UPDATE`, as Slack's app.
            flags: Some(2),
            client: Some(ClientDetails {
                app_name: Some("rlack".to_owned()),
                app_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
                client_source: Some("rlack".to_owned()),
                // The protocol's version this speaks.
                chime_sdk_version: Some("3.32.0".to_owned()),
                os_name: Some(std::env::consts::OS.to_owned()),
            }),
            audio_session_id: Some(uuid::Uuid::new_v4().as_u64_pair().0 >> 32),
            wants_compressed_sdp: Some(false),
        };
        self.send(Frame { kind: kind::JOIN, join: Some(join), ..Frame::default() }).await?;
        loop {
            let frame = self.next().await?;
            if frame.kind == kind::JOIN_ACK {
                return frame.join_ack.and_then(|ack| ack.relay).context("no media servers");
            }
        }
    }

    /// Hands over the media offer, asking for `videos`: the stream for each
    /// of its video sections, in order, zero for those that carry none, as the
    /// one with what we `show`. The answer comes as a frame's `subscribe_ack`.
    pub async fn subscribe(
        &mut self,
        room: &Room,
        sdp: String,
        videos: Vec<u32>,
        show: Option<Kind>,
        muted: bool,
    ) -> Result<()> {
        // As Slack's app describes its voice, down to a voice's frame rate.
        let voice = Stream {
            stream_id: Some(1),
            framerate: Some(15),
            max_bitrate_kbps: Some(600),
            track_label: Some("AmazonChimeExpressAudio".to_owned()),
            group_id: Some(1),
            avg_bitrate_bps: Some(400_000),
            attendee_id: Some(room.attendee.clone()),
            media_type: Some(1),
            external_user_id: None,
        };
        let video = show.map(|kind| Stream {
            stream_id: Some(2),
            framerate: Some(crate::capture::RATE),
            max_bitrate_kbps: Some(kind.kbps()),
            track_label: Some("AmazonChimeExpressVideo".to_owned()),
            group_id: Some(2),
            avg_bitrate_bps: Some(0),
            attendee_id: Some(room.attendee.clone()),
            media_type: Some(VIDEO),
            external_user_id: None,
        });
        let subscribe = Subscribe {
            // Whether video is only received, or sent too.
            duplex: Some(if video.is_some() { 3 } else { 1 }),
            send_streams: std::iter::once(voice).chain(video).collect(),
            receive_stream_ids: videos,
            sdp_offer: Some(sdp),
            audio_host: Some(room.audio_host.clone()),
            audio_checkin: Some(false),
            audio_muted: Some(muted),
        };
        self.send(Frame { kind: kind::SUBSCRIBE, subscribe: Some(subscribe), ..Frame::default() }).await
    }

    /// Tells the others' apps something.
    pub async fn tell(&mut self, topic: &str, data: Vec<u8>) -> Result<()> {
        let message = DataMessage { topic: Some(topic.to_owned()), data: Some(data), ..DataMessage::default() };
        let data = Some(DataMessages { messages: vec![message] });
        self.send(Frame { kind: kind::DATA, data, ..Frame::default() }).await
    }

    /// Tells the others whether we are muted.
    pub async fn mute(&mut self, muted: bool) -> Result<()> {
        let audio_control = Some(AudioControl { muted: Some(muted) });
        self.send(Frame { kind: kind::AUDIO_CONTROL, audio_control, ..Frame::default() }).await
    }

    pub async fn leave(mut self) -> Result<()> {
        self.send(Frame { kind: kind::LEAVE, leave: Some(Leave {}), ..Frame::default() }).await?;
        self.socket.close(None).await?;
        Ok(())
    }
}
