//! Drawing over a screen someone shares. Slack's apps tell each other the
//! strokes in messages of their own through the meeting; whoever shares says
//! whether theirs can be drawn on. Strokes fade on their own soon after.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Pos2, pos2};
use prost::Message as _;

/// The topic of the messages between Slack's apps.
pub const TOPIC: &str = "data-channel";

/// Slack's `PeerMessage`, the parts about drawing.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Peer {
    #[prost(message, optional, tag = "2")]
    pub draw: Option<Draw>,
    /// The attendee who sends it.
    #[prost(string, tag = "4")]
    pub from: String,
    #[prost(message, optional, tag = "5")]
    pub capabilities: Option<Capabilities>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Capabilities {
    /// Whether the screen they share can be drawn on.
    #[prost(bool, tag = "1")]
    pub draw: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Draw {
    #[prost(int32, tag = "1")]
    kind: i32,
    #[prost(message, optional, tag = "2")]
    segment: Option<Segment>,
    #[prost(int32, tag = "3")]
    hue: i32,
    /// The attendee whose screen it is on.
    #[prost(string, tag = "4")]
    pub on: String,
    #[prost(double, tag = "5")]
    x: f64,
    #[prost(double, tag = "6")]
    y: f64,
}

/// A Bézier curve, from 0 to 1 across the screen and down it.
#[derive(Clone, PartialEq, prost::Message)]
struct Segment {
    #[prost(message, optional, tag = "1")]
    a: Option<Point>,
    #[prost(message, optional, tag = "2")]
    b: Option<Point>,
    #[prost(message, optional, tag = "3")]
    c: Option<Point>,
    #[prost(message, optional, tag = "4")]
    d: Option<Point>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Point {
    #[prost(double, tag = "1")]
    x: f64,
    #[prost(double, tag = "2")]
    y: f64,
}

/// `Draw::kind`.
mod kind {
    pub const NEW: i32 = 1;
    pub const EDIT: i32 = 2;
    pub const END: i32 = 3;
    pub const HUE: i32 = 4;
    pub const POSITION: i32 = 5;
}

pub type Curve = [Pos2; 4];

/// Something done with someone's pencil.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    /// Another piece of the line.
    New(Curve),
    /// The last piece, as it goes on.
    Edit(Curve),
    /// The pencil is up.
    End,
    Hue(i32),
    /// The pencil is here, drawing nothing.
    Position(Pos2),
}

impl Stroke {
    fn read(draw: &Draw) -> Option<Self> {
        let curve = || {
            let segment = draw.segment.as_ref()?;
            let point = |point: &Option<Point>| {
                let point = point.clone().unwrap_or_default();
                pos2(point.x as f32, point.y as f32)
            };
            let curve = [point(&segment.a), point(&segment.b), point(&segment.c), point(&segment.d)];
            curve.iter().all(|point| point.is_finite()).then_some(curve)
        };
        Some(match draw.kind {
            kind::NEW => Self::New(curve()?),
            kind::EDIT => Self::Edit(curve()?),
            kind::END => Self::End,
            kind::HUE => Self::Hue(draw.hue),
            kind::POSITION => Self::Position(Some(pos2(draw.x as f32, draw.y as f32)).filter(|at| at.is_finite())?),
            _ => return None,
        })
    }

    /// As the others are told it: drawn by us, `from`, over the screen of the
    /// attendee `on`.
    pub fn message(self, from: &str, on: &str) -> Vec<u8> {
        let point = |point: Pos2| Some(Point { x: point.x.into(), y: point.y.into() });
        let segment = |[a, b, c, d]: Curve| Some(Segment { a: point(a), b: point(b), c: point(c), d: point(d) });
        let blank = Draw { on: on.to_owned(), ..Draw::default() };
        let draw = match self {
            Self::New(curve) => Draw { kind: kind::NEW, segment: segment(curve), ..blank },
            Self::Edit(curve) => Draw { kind: kind::EDIT, segment: segment(curve), ..blank },
            Self::End => Draw { kind: kind::END, ..blank },
            Self::Hue(hue) => Draw { kind: kind::HUE, hue, ..blank },
            Self::Position(at) => Draw { kind: kind::POSITION, x: at.x.into(), y: at.y.into(), ..blank },
        };
        Peer { draw: Some(draw), from: from.to_owned(), capabilities: None }.encode_to_vec()
    }
}

/// Tells the others whether the screen we share, as the attendee `from`, can
/// be drawn on.
pub fn allow(from: &str, draw: bool) -> Vec<u8> {
    Peer { draw: None, from: from.to_owned(), capabilities: Some(Capabilities { draw }) }.encode_to_vec()
}

/// From the pencil up until the line starts to fade.
const REST: Duration = Duration::from_millis(700);
/// The same with the pencil still down and quiet: its end may be lost.
const QUIET: Duration = Duration::from_secs(5);
/// How long a line takes to go.
const FADE: Duration = Duration::from_secs(3);

/// What one person has drawn.
#[derive(Clone, Debug)]
struct Line {
    curves: Vec<Curve>,
    hue: i32,
    /// Where their pencil is, while it is known.
    pencil: Option<Pos2>,
    /// When the line starts to fade, and when the pencil is forgotten.
    fades: Instant,
    rests: Instant,
}

/// Someone's line as it shows now.
pub struct Shown {
    pub user: String,
    pub curves: Vec<Curve>,
    pub hue: i32,
    /// From 1 down to 0 as it fades.
    pub strength: f32,
    pub pencil: Option<Pos2>,
}

#[derive(Default)]
struct Drawn {
    /// Whether whoever shares lets others draw.
    open: bool,
    /// By the person drawing.
    lines: BTreeMap<String, Line>,
}

/// What is drawn over one person's screen.
#[derive(Clone, Default)]
pub struct Ink(Arc<Mutex<Drawn>>);

impl PartialEq for Ink {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Ink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ink")
    }
}

impl Ink {
    pub fn open(&self) -> bool {
        self.0.lock().expect("ink").open
    }

    pub fn set_open(&self, open: bool) {
        self.0.lock().expect("ink").open = open;
    }

    /// Someone drew over it, or stopped.
    pub fn hear(&self, user: &str, draw: &Draw) {
        if let Some(stroke) = Stroke::read(draw) {
            self.draw(user, stroke, Instant::now());
        }
    }

    pub fn draw(&self, user: &str, stroke: Stroke, now: Instant) {
        let mut drawn = self.0.lock().expect("ink");
        let line = drawn.lines.entry(user.to_owned()).or_insert_with(|| Line {
            curves: Vec::new(),
            hue: 0,
            pencil: None,
            fades: now + QUIET,
            rests: now + QUIET,
        });
        line.rests = now + QUIET;
        match stroke {
            Stroke::New(curve) => {
                if now >= line.fades + FADE {
                    line.curves.clear();
                }
                line.curves.push(curve);
                line.pencil = Some(curve[3]);
                line.fades = now + QUIET;
            }
            Stroke::Edit(curve) => {
                line.curves.pop();
                line.curves.push(curve);
                line.pencil = Some(curve[3]);
                line.fades = now + QUIET;
            }
            Stroke::End => {
                line.pencil = None;
                line.fades = line.fades.min(now + REST);
            }
            Stroke::Hue(hue) => line.hue = hue,
            Stroke::Position(at) => line.pencil = Some(at),
        }
    }

    /// The lines there are at `now`, and how soon that changes.
    pub fn lines(&self, now: Instant) -> (Vec<Shown>, Option<Duration>) {
        let mut drawn = self.0.lock().expect("ink");
        for line in drawn.lines.values_mut() {
            if now >= line.fades + FADE {
                line.curves.clear();
            }
            if now >= line.rests {
                line.pencil = None;
            }
        }
        // Their colour is kept: it is only told when they start.
        let shown = drawn.lines.iter().filter(|(_, line)| !line.curves.is_empty() || line.pencil.is_some());
        let mut next: Option<Duration> = None;
        let lines = shown.map(|(user, line)| {
            let faded = now.saturating_duration_since(line.fades);
            let mut soon = line.rests.saturating_duration_since(now);
            if !line.curves.is_empty() {
                let still = line.fades.saturating_duration_since(now);
                soon = if line.pencil.is_some() { soon.min(still) } else { still };
            }
            next = Some(next.map_or(soon, |next| next.min(soon)));
            Shown {
                user: user.clone(),
                curves: line.curves.clone(),
                hue: line.hue,
                strength: 1.0 - (faded.as_secs_f32() / FADE.as_secs_f32()).min(1.0),
                pencil: line.pencil,
            }
        });
        let lines = lines.collect();
        (lines, next)
    }
}

/// Makes a smooth line of where the pointer goes, piece by piece: each goes
/// from halfway to one point to halfway to the next, bending at the point.
#[derive(Clone)]
pub struct Pencil {
    last: Pos2,
    middle: Pos2,
}

impl Pencil {
    /// Puts the pencil down.
    pub fn down(at: Pos2) -> (Self, Stroke) {
        (Self { last: at, middle: at }, Stroke::New([at; 4]))
    }

    /// Where it is.
    pub fn at(&self) -> Pos2 {
        self.last
    }

    pub fn to(&mut self, at: Pos2) -> Stroke {
        let middle = self.last.lerp(at, 0.5);
        let curve = [self.middle, self.middle.lerp(self.last, 2.0 / 3.0), middle.lerp(self.last, 2.0 / 3.0), middle];
        (self.last, self.middle) = (at, middle);
        Stroke::New(curve)
    }

    /// The last piece, up to where the pencil comes up.
    pub fn up(self) -> Stroke {
        let (from, to) = (self.middle, self.last);
        Stroke::New([from, from.lerp(to, 1.0 / 3.0), from.lerp(to, 2.0 / 3.0), to])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_travel() {
        let curve = [pos2(0.0, 0.25), pos2(0.5, 0.5), pos2(0.75, 1.0), pos2(1.0, 0.125)];
        for stroke in [Stroke::New(curve), Stroke::Edit(curve), Stroke::End, Stroke::Hue(210), Stroke::Position(curve[1])] {
            let peer = Peer::decode(stroke.message("me", "them").as_slice()).unwrap();
            assert_eq!(peer.from, "me");
            let draw = peer.draw.unwrap();
            assert_eq!(draw.on, "them");
            assert_eq!(Stroke::read(&draw), Some(stroke));
        }
        assert_eq!(Stroke::read(&Draw { kind: kind::NEW, ..Draw::default() }), None);
    }

    #[test]
    fn lines_fade_once_the_pencil_is_up() {
        let (ink, start) = (Ink::default(), Instant::now());
        let strength = |at: Duration| ink.lines(start + at).0.first().map(|line| (line.curves.len(), line.strength));
        let (mut pencil, down) = Pencil::down(pos2(0.1, 0.1));
        ink.draw("U1", Stroke::Hue(90), start);
        ink.draw("U1", down, start);
        ink.draw("U1", pencil.to(pos2(0.5, 0.1)), start);
        ink.draw("U1", pencil.up(), start);
        assert_eq!(strength(REST * 2), Some((3, 1.0)), "still drawing");
        ink.draw("U1", Stroke::End, start);
        assert_eq!(strength(REST), Some((3, 1.0)));
        assert_eq!(ink.lines(start).1, Some(REST), "wakes to fade");
        assert_eq!(strength(REST + FADE / 2), Some((3, 0.5)));
        // Again while it goes: the whole of it is back.
        ink.draw("U1", down, start + REST + FADE / 2);
        assert_eq!(strength(REST + FADE / 2), Some((4, 1.0)));
        ink.draw("U1", Stroke::End, start + REST + FADE / 2);
        assert_eq!(strength((REST + FADE) * 2), None);
        // A new one, its colour known.
        ink.draw("U1", down, start + FADE * 5);
        let (lines, _) = ink.lines(start + FADE * 5);
        assert_eq!((lines[0].curves.len(), lines[0].hue), (1, 90));
        // Its end never came.
        assert_eq!(strength(FADE * 5 + QUIET + FADE), None);
    }

    #[test]
    fn a_pencil_line_has_no_gaps() {
        let (mut pencil, down) = Pencil::down(pos2(0.0, 0.0));
        let mut strokes = vec![down];
        strokes.extend([pos2(0.2, 0.0), pos2(0.4, 0.3), pos2(0.4, 0.8)].map(|at| pencil.to(at)));
        strokes.push(pencil.up());
        let mut end = pos2(0.0, 0.0);
        for stroke in strokes {
            let Stroke::New(curve) = stroke else { panic!("{stroke:?}") };
            assert_eq!(curve[0], end);
            end = curve[3];
        }
        assert_eq!(end, pos2(0.4, 0.8));
    }
}
