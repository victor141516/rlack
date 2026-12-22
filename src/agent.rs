//! AI agents' way in: a local MCP server (`http://127.0.0.1:<port>/mcp`)
//! whose tools work the open workspaces as the interface does. Tools run
//! on the runtime and hand their work on a workspace to the window's
//! thread through [`Desk`], where it goes through the same `Workspace`
//! operations and backend commands as a click.
//!
//! Off until turned on in Preferences, and only for clients that carry its
//! token.

mod markup;
mod server;
mod tools;

use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::oneshot;

use crate::app::App;
use crate::settings;

/// How long the window may take to get to a tool's work.
const WINDOW: Duration = Duration::from_secs(15);

type Task = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

/// Hands work to the window's thread, which owns the workspaces.
#[derive(Clone)]
pub struct Desk {
    tasks: mpsc::Sender<Task>,
    ctx: egui::Context,
}

impl Desk {
    /// Runs `work` between two frames and returns what it does. Given up
    /// on (the window is stuck, the client left), it never runs.
    async fn app<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut App, &egui::Context) -> R + Send + 'static,
    ) -> Result<R> {
        let (tx, rx) = oneshot::channel();
        let task: Task = Box::new(move |app, ctx| {
            if !tx.is_closed() {
                let _ = tx.send(work(app, ctx));
            }
        });
        self.tasks.send(task).ok().context("agents' access to rlack was turned off")?;
        self.ctx.request_repaint();
        tokio::time::timeout(WINDOW, rx)
            .await
            .context("rlack's window isn't answering")?
            .context("agents' access to rlack was turned off")
    }
}

/// The server while it runs; dropping it stops it, and refuses the tasks
/// of connections still open.
struct Running {
    server: tokio::task::JoinHandle<()>,
    tasks: mpsc::Receiver<Task>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Agents' access, as Preferences shows it and the settings keep it.
pub struct Agents {
    runtime: tokio::runtime::Handle,
    ctx: egui::Context,
    port: u16,
    token: Arc<Mutex<String>>,
    running: Option<Running>,
    /// Why the server couldn't start.
    pub error: Option<String>,
}

impl Agents {
    /// Starts the server if the settings say so. Screenshots leave the
    /// settings alone and take `RLACK_MCP=port:token`.
    pub fn new(runtime: tokio::runtime::Handle, ctx: egui::Context) -> Self {
        let (port, token, enabled) = if crate::snapshot::enabled() {
            let given = std::env::var("RLACK_MCP").unwrap_or_default();
            match given.split_once(':').and_then(|(port, token)| Some((port.parse().ok()?, token))) {
                Some((port, token)) => (port, token.to_owned(), true),
                None => (settings::Agents::default().port, "token".to_owned(), false),
            }
        } else {
            let saved = settings::load().agents;
            (saved.port, saved.token, saved.enabled)
        };
        let mut agents = Self {
            runtime,
            ctx,
            port,
            token: Arc::new(Mutex::new(token)),
            running: None,
            error: None,
        };
        if enabled {
            agents.start();
        }
        agents
    }

    pub fn enabled(&self) -> bool {
        self.running.is_some()
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn token(&self) -> String {
        self.token.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// What to paste to an agent, whichever it is, for it to set itself up.
    pub fn setup(&self) -> String {
        let (address, token) = (self.address(), self.token());
        format!(
            "\
I want you to install an MCP server in yourself, so that you can use my Slack through rlack, the Slack client open on \
this computer. Set it up in the MCP configuration of the agent or program you are running in, the way its \
documentation says.

- Name: rlack
- Transport: Streamable HTTP (a remote or \"http\" server in most configurations; not stdio, not SSE)
- URL: {address}
- HTTP header on every request: Authorization: Bearer {token}

Many programs take it as JSON like this; the names of the keys and the file change from one to another, so check yours:

{{
  \"mcpServers\": {{
    \"rlack\": {{
      \"type\": \"http\",
      \"url\": \"{address}\",
      \"headers\": {{ \"Authorization\": \"Bearer {token}\" }}
    }}
  }}
}}

Notes:
- There is nothing to download or start: the server is rlack itself. It only answers on this computer, while rlack is \
open and Preferences > AI agents is on.
- It takes the token above and no other sign-in: skip OAuth if you are offered it.
- The token lets anyone act as me in Slack. Put it in my user configuration, not in a project's files or anything \
that gets committed or shared, and don't repeat it in your answers.
- Keep the MCP servers I already have.
- If you can only run stdio servers, use a bridge from stdio to Streamable HTTP, such as mcp-remote.

When you are done, check that it works by listing its tools or calling list_workspaces, which only reads. If you must \
be restarted first, tell me. Don't send, edit or delete anything in Slack to test it.
"
        )
    }

    /// Turns the server on or off, now and for the next launches.
    pub fn set_enabled(&mut self, on: bool) {
        self.running = None;
        self.error = None;
        if on {
            self.start();
        }
        self.save();
    }

    /// Replaces the token: clients with the old one are refused.
    pub fn new_token(&mut self) {
        self.renew_token();
        self.save();
    }

    fn renew_token(&self) {
        let random = || uuid::Uuid::new_v4().simple().to_string();
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = format!("{}{}", random(), random());
    }

    fn start(&mut self) {
        if self.token().is_empty() {
            self.renew_token();
        }
        let (tx, rx) = mpsc::channel();
        let desk = Desk {
            tasks: tx,
            ctx: self.ctx.clone(),
        };
        match server::start(&self.runtime, self.port, self.token.clone(), desk) {
            Ok(server) => self.running = Some(Running { server, tasks: rx }),
            Err(error) => {
                log::warn!("agents: {error:#}");
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    fn save(&self) {
        if crate::snapshot::enabled() {
            return;
        }
        let mut settings = settings::load();
        settings.agents = settings::Agents {
            enabled: self.enabled(),
            port: self.port,
            token: self.token(),
        };
        if let Err(error) = settings::save(&settings) {
            log::error!("saving settings: {error:#}");
        }
    }

    /// The work tools asked for since the last frame.
    fn tasks(&self) -> Vec<Task> {
        self.running.as_ref().map(|running| running.tasks.try_iter().collect()).unwrap_or_default()
    }
}

/// Once per frame, before drawing: does the work agents' tools asked for.
pub fn work(app: &mut App, ctx: &egui::Context) {
    for task in app.agents.tasks() {
        task(app, ctx);
    }
}
