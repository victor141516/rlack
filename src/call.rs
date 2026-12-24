//! A huddle we are in. Slack's huddles are voice meetings of Amazon Chime,
//! which `rooms.join` lets us into: a control socket ([`signal`]) and a
//! WebRTC connection ([`media`]) between them and the sound devices
//! ([`sound`]), with the others' cameras and shared screens ([`video`])
//! while they are watched. Slack counts us in while the media is connected.
//!
//! Each call runs on a thread of its own; the interface reads its [`State`]
//! and gives it orders.

pub mod ink;
mod media;
mod present;
mod show;
mod signal;
pub mod sound;
pub mod video;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::Value;
use tokio::sync::mpsc;

use ink::{Ink, Peer, Stroke};
use media::Media;
use present::Presentation;
use prost::Message as _;
use show::{Kind, Show, Way};
use signal::{DataMessage, Signal, Voices, Volumes};
use sound::{Cleaner, Devices, Microphone, Speaker};
use video::{CONTENT, Feed, Video};

use crate::capture::Outlet;
use crate::capture::camera::Camera;
use crate::capture::screen::Source;

/// The way into a huddle, as `rooms.join` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    signaling_url: String,
    audio_host: String,
    attendee: String,
    token: String,
}

impl Room {
    /// Slack's `call`.
    pub fn from_json(call: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let (meeting, attendee) = (&call["free_willy"]["meeting"], &call["free_willy"]["attendee"]);
        Some(Self {
            signaling_url: text(&meeting["MediaPlacement"]["SignalingUrl"])?,
            audio_host: text(&meeting["MediaPlacement"]["AudioHostUrl"])?,
            attendee: text(&attendee["AttendeeId"])?,
            token: text(&attendee["JoinToken"])?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Joining,
    On(Instant),
    /// We hung up.
    Left,
    /// It failed, or the connection was lost.
    Lost,
}

/// How a call is going.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub phase: Phase,
    pub muted: bool,
    /// The people talking now, and those muted, by id: the others, not us.
    pub talking: HashSet<String>,
    pub silent: HashSet<String>,
    pub self_talking: bool,
    /// The cameras and the screens shared, screens first: ones that aren't
    /// watched have no picture.
    pub videos: Vec<Video>,
    /// Our own camera, while it is on.
    pub camera: Option<Feed>,
    pub sharing: Option<Sharing>,
    /// What is wrong: why it was lost, or a device that can't be used.
    pub trouble: Option<String>,
}

/// What we are sharing.
#[derive(Clone, Debug)]
pub struct Sharing {
    pub source: Source,
    /// What the others draw over it.
    pub ink: Ink,
}

impl Sharing {
    pub fn label(&self) -> String {
        format!("You're sharing {}", self.source.name)
    }
}

impl PartialEq for Sharing {
    fn eq(&self, other: &Self) -> bool {
        self.ink == other.ink
    }
}

enum Order {
    Mute(bool),
    Use(Devices),
    Watch(bool),
    Camera(bool),
    Share(Option<Source>),
    /// Over the screen this attendee shares.
    Draw(String, Stroke),
    HangUp,
}

pub struct Call {
    pub channel: String,
    state: Shared,
    orders: mpsc::UnboundedSender<Order>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Clone)]
struct Shared {
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
}

impl Shared {
    fn read(&self) -> State {
        self.state.lock().expect("call").clone()
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.state.lock().expect("call");
        let before = state.clone();
        change(&mut state);
        if *state != before {
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

impl Call {
    pub fn start(channel: &str, room: Room, muted: bool, devices: Devices, ctx: egui::Context) -> Result<Self> {
        let state = State {
            phase: Phase::Joining,
            muted,
            talking: HashSet::new(),
            silent: HashSet::new(),
            self_talking: false,
            videos: Vec::new(),
            camera: None,
            sharing: None,
            trouble: None,
        };
        let state = Shared { state: Arc::new(Mutex::new(state)), ctx };
        let (orders, incoming) = mpsc::unbounded_channel();
        let shared = state.clone();
        let thread = std::thread::Builder::new().name("huddle".to_owned()).spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                Ok(runtime) => runtime,
                Err(error) => return log::error!("huddle: {error}"),
            };
            let ended = runtime.block_on(run(&room, devices, incoming, &shared));
            shared.change(|state| match ended {
                Ok(()) => state.phase = Phase::Left,
                Err(error) => {
                    log::warn!("huddle: {error:#}");
                    state.phase = Phase::Lost;
                    state.trouble = Some(format!("{error:#}"));
                }
            });
        })?;
        Ok(Self { channel: channel.to_owned(), state, orders, thread: Some(thread) })
    }

    pub fn state(&self) -> State {
        self.state.read()
    }

    pub fn mute(&self, on: bool) {
        let _ = self.orders.send(Order::Mute(on));
    }

    pub fn use_devices(&self, devices: Devices) {
        let _ = self.orders.send(Order::Use(devices));
    }

    /// Receives the others' videos, or stops.
    pub fn watch(&self, on: bool) {
        let _ = self.orders.send(Order::Watch(on));
    }

    /// Turns our camera on or off.
    pub fn camera(&self, on: bool) {
        let _ = self.orders.send(Order::Camera(on));
    }

    /// Shares a screen or a window instead of what was shared, or nothing.
    pub fn share(&self, source: Option<Source>) {
        let _ = self.orders.send(Order::Share(source));
    }

    /// Draws over the screen this attendee shares, for everyone.
    pub fn draw(&self, on: &str, stroke: Stroke) {
        let _ = self.orders.send(Order::Draw(on.to_owned(), stroke));
    }

    pub fn hang_up(&self) {
        let _ = self.orders.send(Order::HangUp);
    }

    /// Hangs up and waits a moment for it, before rlack closes: the others
    /// would keep seeing us there.
    pub fn end(mut self) {
        self.hang_up();
        let Some(thread) = self.thread.take() else {
            return;
        };
        let limit = Instant::now() + Duration::from_secs(2);
        while !thread.is_finished() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.hang_up();
    }
}

/// The huddle's own window, where the videos show.
pub fn window() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("huddle")
}

/// The window over the screen we share, where the others' drawings show.
pub fn overlay() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("huddle overlay")
}

/// Slack's id for the person in `<team>-<room>-<user>`.
fn user(external: &str) -> Option<&str> {
    external.rsplit('-').find(|part| part.starts_with(['U', 'W']))
}

/// Whose each voice of the meeting is, and how it is. The server only tells
/// what changes.
#[derive(Default)]
struct People {
    users: HashMap<u32, String>,
    muted: HashMap<u32, bool>,
    volumes: HashMap<u32, u32>,
    /// When each was last loud.
    spoke: HashMap<u32, Instant>,
}

impl People {
    fn learn(&mut self, voices: &Voices) {
        for voice in &voices.streams {
            // Whoever shares a screen has another attendee for it, that is
            // always muted.
            if voice.attendee_id().ends_with(CONTENT) {
                continue;
            }
            let id = voice.stream();
            if voice.dropped() {
                self.users.remove(&id);
                self.muted.remove(&id);
                self.volumes.remove(&id);
                self.spoke.remove(&id);
                continue;
            }
            if let Some(user) = user(voice.external_user_id()) {
                self.users.insert(id, user.to_owned());
            }
            if let Some(muted) = voice.muted {
                self.muted.insert(id, muted);
            }
        }
    }

    fn silent(&self) -> HashSet<String> {
        let muted = self.muted.iter().filter(|(_, muted)| **muted);
        muted.filter_map(|(id, _)| self.users.get(id).cloned()).collect()
    }

    fn hear(&mut self, volumes: &Volumes) {
        for state in &volumes.states {
            if let Some(volume) = state.volume {
                self.volumes.insert(state.stream(), volume);
            }
        }
    }

    fn talking(&mut self, now: Instant) -> HashSet<String> {
        for (&id, &volume) in &self.volumes {
            if volume < QUIET && !self.muted.get(&id).is_some_and(|muted| *muted) {
                self.spoke.insert(id, now);
            }
        }
        let talking = self.spoke.iter().filter(|(_, at)| now.duration_since(**at) < PAUSE);
        talking.filter_map(|(id, _)| self.users.get(id).cloned()).collect()
    }
}

/// How far under the loudest there is, in decibels, stops being talking.
const QUIET: u32 = 42;
/// The silences between words are talking too.
const PAUSE: Duration = Duration::from_millis(700);

/// Waits for the call to be hung up. The other orders go to `early`, for when
/// it is on.
async fn hung_up(orders: &mut mpsc::UnboundedReceiver<Order>, early: &mut VecDeque<Order>, state: &Shared) {
    loop {
        match orders.recv().await {
            Some(Order::Mute(on)) => state.change(|state| state.muted = on),
            Some(order @ (Order::Use(_) | Order::Watch(_) | Order::Camera(_) | Order::Share(_))) => {
                early.push_back(order);
            }
            // Nobody is there yet to share anything.
            Some(Order::Draw(..)) => {}
            Some(Order::HangUp) | None => return,
        }
    }
}

async fn run(
    room: &Room,
    devices: Devices,
    mut orders: mpsc::UnboundedReceiver<Order>,
    state: &Shared,
) -> Result<()> {
    let cleaner = Arc::new(Cleaner::new());
    let speaker = Speaker::new(cleaner.clone());
    let muted = state.read().muted;
    let mut early = VecDeque::new();
    let connecting = async {
        let mut signal = Signal::connect(room).await?;
        let relay = signal.join().await?;
        let media = Media::connect(room, &mut signal, relay, muted, Some(speaker.clone()), Kind::Camera, state.ctx.clone()).await?;
        anyhow::Ok((signal, media))
    };
    let (mut signal, mut media) = tokio::select! {
        connected = tokio::time::timeout(Duration::from_secs(40), connecting) => connected.context("it takes too long")??,
        () = hung_up(&mut orders, &mut early, state) => return Ok(()),
    };
    let mut presentation = None;
    let talk = Talk { room, state, speaker, cleaner, devices };
    let ended = talk.on(&mut signal, &mut media, (early, orders), &mut presentation).await;
    if let Some(presentation) = presentation {
        presentation.stop().await;
    }
    if let Err(error) = signal.leave().await {
        log::debug!("leaving the huddle: {error:#}");
    }
    media.close().await;
    ended
}

/// What someone's app tells the others: a line over a screen, or whether
/// theirs can be drawn on.
fn hear_app(message: &DataMessage, inks: &mut HashMap<String, Ink>) {
    if message.topic() != ink::TOPIC {
        return;
    }
    let Ok(peer) = Peer::decode(message.data()) else { return };
    if let Some(capabilities) = &peer.capabilities {
        inks.entry(message.sender().to_owned()).or_default().set_open(capabilities.draw);
    }
    if let (Some(draw), Some(user)) = (&peer.draw, user(message.sender_user())) {
        if draw.on.is_empty() {
            // From when only one screen could be shared.
            inks.values().for_each(|ink| ink.hear(user, draw));
        } else if let Some(ink) = inks.get(&draw.on) {
            ink.hear(user, draw);
        }
    }
}

/// Turns our camera on, the one chosen if it is there, and shows it through
/// `way`.
fn film(way: &Arc<Way>, devices: &Devices, state: &Shared) -> Option<Show> {
    let (outlet, feed) = (Outlet::default(), Feed::default());
    let show = Camera::start(devices.camera.clone(), outlet.clone())
        .and_then(|camera| Show::start(way.clone(), Box::new(camera), outlet, Some(feed.clone()), state.ctx.clone()));
    match show {
        Ok(show) => {
            state.change(|state| state.camera = Some(feed));
            Some(show)
        }
        Err(error) => {
            state.change(|state| state.trouble = Some(format!("Your camera can't be used: {error:#}")));
            None
        }
    }
}

/// Waits for what is shown to be gone, if anything is.
async fn gone(show: Option<&Show>) -> Result<(), String> {
    match show {
        Some(show) => show.ended().await,
        None => std::future::pending().await,
    }
}

/// The same for a screen being shared.
async fn over(presentation: Option<&mut Presentation>) -> Result<()> {
    match presentation {
        Some(presentation) => presentation.ended().await,
        None => std::future::pending().await,
    }
}

/// The call itself.
struct Talk<'a> {
    room: &'a Room,
    state: &'a Shared,
    speaker: Arc<Speaker>,
    cleaner: Arc<Cleaner>,
    devices: Devices,
}

impl Talk<'_> {
    /// Goes on until someone ends it.
    async fn on(
        self,
        signal: &mut Signal,
        media: &mut Media,
        (mut early, mut orders): (VecDeque<Order>, mpsc::UnboundedReceiver<Order>),
        presentation: &mut Option<Presentation>,
    ) -> Result<()> {
        let Self { room, state, speaker, cleaner, mut devices } = self;
        let mut watching = false;
        let (frames, mut voice) = mpsc::unbounded_channel();
        let muted = state.read().muted;
        let mut microphone = Microphone::new(cleaner, muted, frames)?;
        signal.mute(muted).await?;
        // The playing stream, kept for as long as it is to play.
        let mut playing = None;
        let mut open = |microphone: &mut Microphone, devices: &Devices| {
            playing = None;
            let heard = speaker.open(devices.speaker.as_deref()).map(|stream| playing = stream);
            let trouble = match (microphone.open(devices.microphone.as_deref()), heard) {
                (Err(error), _) => Some(format!("Nobody hears you: {error:#}")),
                (_, Err(error)) => Some(format!("You can't hear anybody: {error:#}")),
                _ => None,
            };
            if let Some(trouble) = &trouble {
                log::warn!("huddle: {trouble}");
            }
            state.change(|state| state.trouble = trouble);
        };
        open(&mut microphone, &devices);
        state.change(|state| state.phase = Phase::On(Instant::now()));

        let mut people = People::default();
        let mut videos: Vec<Video> = Vec::new();
        let mut inks: HashMap<String, Ink> = HashMap::new();
        let mut camera: Option<Show> = None;
        // The answer to the videos last asked for is still to come.
        let mut asked = false;
        let mut spoke: Option<Instant> = None;
        let mut ping = tokio::time::interval(Duration::from_secs(10));
        let mut look = tokio::time::interval(Duration::from_millis(200));
        loop {
            let found = video::videos(&signal.sources, &room.attendee, &videos, &mut inks);
            if found != videos {
                videos = found;
                state.change(|state| state.videos.clone_from(&videos));
            }
            let watched: &[Video] = if watching { &videos } else { &[] };
            if !asked && media.differ(watched, camera.is_some()) {
                let muted = state.read().muted;
                media.ask(room, signal, watched, camera.is_some(), muted).await?;
                asked = true;
            }
            tokio::select! {
                order = async {
                    match early.pop_front() {
                        Some(order) => Some(order),
                        None => orders.recv().await,
                    }
                } => match order {
                    Some(Order::Draw(on, stroke)) => {
                        signal.tell(ink::TOPIC, stroke.message(&room.attendee, &on)).await?;
                    }
                    Some(Order::Watch(on)) => {
                        watching = on;
                        if !on {
                            videos.iter().for_each(|video| video.feed.clear());
                        }
                    }
                    Some(Order::Mute(on)) => {
                        microphone.muted.store(on, std::sync::atomic::Ordering::Relaxed);
                        signal.mute(on).await?;
                        state.change(|state| state.muted = on);
                    }
                    Some(Order::Camera(on)) => {
                        camera = None;
                        state.change(|state| state.camera = None);
                        if on {
                            camera = film(&media.way, &devices, state);
                        }
                    }
                    Some(Order::Share(source)) => {
                        let before = presentation.take();
                        let sharing = source.map(|source| Sharing { source, ink: Ink::default() });
                        if let Some(Sharing { source, ink }) = sharing.clone() {
                            inks.insert(room.attendee.clone(), ink);
                            *presentation = Some(Presentation::start(room, source, before, state.ctx.clone()));
                        } else if let Some(before) = before {
                            tokio::spawn(before.stop());
                        }
                        signal.tell(ink::TOPIC, ink::allow(&room.attendee, sharing.is_some())).await?;
                        state.change(|state| {
                            state.sharing = sharing;
                            state.trouble = None;
                        });
                    }
                    Some(Order::Use(chosen)) => {
                        let other = chosen.camera != devices.camera;
                        devices = chosen;
                        if other && camera.take().is_some() {
                            camera = film(&media.way, &devices, state);
                        }
                        open(&mut microphone, &devices);
                    }
                    Some(Order::HangUp) | None => return Ok(()),
                },
                Some(frame) = voice.recv() => media.say(frame).await?,
                frame = signal.next() => {
                    let frame = frame?;
                    if let Some(voices) = &frame.voices {
                        let known = people.users.len();
                        people.learn(voices);
                        // They don't know what was told before they came.
                        if people.users.len() > known && presentation.is_some() {
                            signal.tell(ink::TOPIC, ink::allow(&room.attendee, true)).await?;
                        }
                        state.change(|state| state.silent = people.silent());
                    }
                    if let Some(volumes) = &frame.volumes {
                        people.hear(volumes);
                    }
                    if let Some(data) = &frame.data {
                        data.messages.iter().for_each(|message| hear_app(message, &mut inks));
                        state.ctx.request_repaint_of(window());
                        state.ctx.request_repaint_of(overlay());
                    }
                    if let Some(answer) = frame.subscribe_ack {
                        media.answer(answer).await?;
                        asked = false;
                    }
                }
                how = gone(camera.as_ref()) => {
                    camera = None;
                    state.change(|state| {
                        state.camera = None;
                        state.trouble = how.err().map(|error| format!("Your camera can't be used: {error}"));
                    });
                }
                how = over(presentation.as_mut()) => {
                    *presentation = None;
                    signal.tell(ink::TOPIC, ink::allow(&room.attendee, false)).await?;
                    state.change(|state| {
                        state.sharing = None;
                        state.trouble = how.err().map(|error| format!("You no longer share your screen: {error:#}"));
                    });
                }
                _ = ping.tick() => signal.ping().await?,
                _ = look.tick() => {
                    let now = Instant::now();
                    if microphone.talking() {
                        spoke = Some(now);
                    }
                    state.change(|state| {
                        state.talking = people.talking(now);
                        state.self_talking = !state.muted && spoke.is_some_and(|at| now.duration_since(at) < PAUSE);
                    });
                    // Unplugged: on to another.
                    if microphone.lost() | speaker.lost() {
                        open(&mut microphone, &devices);
                    }
                }
                () = media.lost() => anyhow::bail!("the connection was lost"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::signal::{Voice, Volume};
    use super::*;

    fn voice(stream: u32, user: Option<&str>, muted: Option<bool>) -> Voice {
        let external_user_id = user.map(|user| format!("T0CUUBJE9JL-R0CV7U54E68-{user}"));
        Voice { stream: Some(stream), attendee_id: None, muted, external_user_id, dropped: None }
    }

    fn set(users: &[&str]) -> HashSet<String> {
        users.iter().map(|&user| user.to_owned()).collect()
    }

    #[test]
    fn voices_have_people_and_some_are_muted() {
        let mut people = People::default();
        people.learn(&Voices { streams: vec![voice(1, Some("U1"), Some(false)), voice(2, Some("W2"), Some(true))] });
        assert_eq!(people.silent(), set(&["W2"]));
        // Later ones say no name.
        people.learn(&Voices { streams: vec![voice(1, None, Some(true)), voice(2, None, Some(false))] });
        assert_eq!(people.silent(), set(&["U1"]));
        let hear = |people: &mut People, volumes: &[(u32, u32)]| {
            let volume = |&(stream, volume): &(u32, u32)| Volume { stream: Some(stream), volume: Some(volume) };
            people.hear(&Volumes { states: volumes.iter().map(volume).collect() });
        };
        let start = Instant::now();
        hear(&mut people, &[(1, 10), (2, 20), (3, 5)]);
        assert_eq!(people.talking(start), set(&["W2"]));
        // As loud as before, so nothing said about it.
        hear(&mut people, &[(3, 6)]);
        assert_eq!(people.talking(start + PAUSE), set(&["W2"]));
        hear(&mut people, &[(2, 80)]);
        assert_eq!(people.talking(start + PAUSE * 3 / 2), set(&["W2"]), "between words");
        assert!(people.talking(start + PAUSE * 2).is_empty());
        people.learn(&Voices { streams: vec![Voice { dropped: Some(true), ..voice(1, None, None) }] });
        assert!(people.silent().is_empty() && !people.users.contains_key(&1));
    }

    #[test]
    fn a_room_needs_all_of_its_way_in() {
        let call = serde_json::json!({ "call_id": "R1", "free_willy": {
            "meeting": { "MediaPlacement": { "SignalingUrl": "wss://a", "AudioHostUrl": "b:3478" } },
            "attendee": { "AttendeeId": "c", "JoinToken": "d" },
        }});
        assert!(Room::from_json(&call).is_some_and(|room| room.signaling_url == "wss://a" && room.token == "d"));
        assert_eq!(Room::from_json(&serde_json::json!({ "call_id": "R1" })), None);
    }
}
