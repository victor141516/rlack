//! Systems whose screens rlack can't capture: on Linux it would take
//! `PipeWire`, which not every computer that runs rlack has.

use std::convert::Infallible;

use anyhow::{Result, bail};

use super::{Outlet, Source, Use};

pub type Target = Infallible;

pub fn sources() -> Result<Vec<Source>> {
    bail!("rlack can only share screens on Windows and macOS")
}

pub fn area(target: &Target, _: &egui::Context) -> Option<egui::Rect> {
    match *target {}
}

pub struct Capture;

impl Capture {
    pub fn start(target: &Target, _: Use, _: Outlet) -> Result<Self> {
        match *target {}
    }
}
