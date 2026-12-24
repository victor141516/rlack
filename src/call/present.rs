//! Sharing our screen. It isn't us who shows it in the meeting but another
//! attendee of ours, with a connection of its own.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::Room;
use super::media::Media;
use super::show::{Kind, Show};
use super::signal::Signal;
use super::video::CONTENT;
use crate::capture::Outlet;
use crate::capture::screen::Source;

/// A screen or a window being shared.
pub struct Presentation {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<()>>,
}

impl Presentation {
    /// Shares `source`, once whatever was shared `before` no longer is.
    pub fn start(room: &Room, source: Source, before: Option<Self>, ctx: egui::Context) -> Self {
        let room = Room {
            attendee: format!("{}{CONTENT}", room.attendee),
            token: format!("{}{CONTENT}", room.token),
            ..room.clone()
        };
        let (stop, mut stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            if let Some(before) = before {
                before.stop().await;
            }
            present(&room, source, &mut stopped, ctx).await
        });
        Self { stop, task }
    }

    /// Waits for it to end by itself: the window closed, or it failed.
    pub async fn ended(&mut self) -> Result<()> {
        (&mut self.task).await?
    }

    /// Stops sharing, and waits a moment for the others to be told.
    pub async fn stop(self) {
        let _ = self.stop.send(());
        if let Ok(Ok(Err(error))) = tokio::time::timeout(Duration::from_secs(2), self.task).await {
            log::info!("huddle: the shared screen ended: {error:#}");
        }
    }
}

async fn present(
    room: &Room,
    source: Source,
    stopped: &mut oneshot::Receiver<()>,
    ctx: egui::Context,
) -> Result<()> {
    let outlet = Outlet::default();
    let pictures = outlet.clone();
    // Starting to capture takes a moment.
    let capture = tokio::task::spawn_blocking(move || source.capture(pictures)).await??;
    let connecting = async {
        let mut signal = Signal::connect(room).await?;
        let relay = signal.join().await?;
        let media = Media::connect(room, &mut signal, relay, true, None, Kind::Screen, ctx.clone()).await?;
        anyhow::Ok((signal, media))
    };
    let (mut signal, mut media) = tokio::select! {
        connected = tokio::time::timeout(Duration::from_secs(40), connecting) => {
            connected.map_err(|_| anyhow!("it takes too long"))??
        }
        _ = &mut *stopped => return Ok(()),
    };
    let show = Show::start(media.way.clone(), Box::new(capture), outlet, None, ctx)?;
    let ended = tokio::select! {
        ended = keep(room, &mut signal, &mut media) => ended,
        ended = show.ended() => ended.map_err(|error| anyhow!(error)),
        _ = stopped => Ok(()),
    };
    if let Err(error) = signal.leave().await {
        log::debug!("huddle: {error:#}");
    }
    media.close().await;
    ended
}

/// Shows the screen and keeps the connection up, until it fails.
async fn keep(room: &Room, signal: &mut Signal, media: &mut Media) -> Result<()> {
    media.ask(room, signal, &[], true, true).await?;
    let mut ping = tokio::time::interval(Duration::from_secs(10));
    loop {
        tokio::select! {
            frame = signal.next() => {
                if let Some(answer) = frame?.subscribe_ack {
                    media.answer(answer).await?;
                }
            }
            _ = ping.tick() => signal.ping().await?,
            () = media.lost() => bail!("the connection was lost"),
        }
    }
}
