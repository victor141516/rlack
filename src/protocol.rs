//! The browser hands a sign-in back the way it does to Slack's own desktop
//! app: Slack's page opens `slack://<team>/magic-login/<code>`. While a
//! sign-in is in progress rlack is the `slack://` handler (whatever was
//! registered before is put back afterwards), the browser starts a second
//! rlack with the link, and that one passes it to the running window
//! over a local socket and exits.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

/// Where the running window listens for links from a second launch.
const PORT: u16 = 47819;

/// A `slack://` link passed on the command line.
pub fn link_from_args() -> Option<String> {
    std::env::args().skip(1).find(|arg| is_login_link(arg))
}

pub fn is_login_link(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("slack://") && text.contains("/magic-login/")
}

/// Hands `link` to a running rlack. False when none is running.
pub fn forward(link: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, PORT).into(), Duration::from_secs(1))
    else {
        return false;
    };
    stream.write_all(link.trim().as_bytes()).is_ok() && stream.write_all(b"\n").is_ok()
}

/// Listens for links from later launches; each one wakes the window.
pub fn listen(ctx: egui::Context) -> Option<mpsc::Receiver<String>> {
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
        Ok(listener) => listener,
        Err(error) => {
            log::warn!("sign-in link listener: {error}");
            return None;
        }
    };
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("rlack-links".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                if BufReader::new(stream).read_line(&mut line).is_ok() && is_login_link(&line) {
                    let _ = tx.send(line.trim().to_owned());
                    ctx.request_repaint();
                }
            }
        })
        .ok()?;
    Some(rx)
}

/// The `slack://` handler while a sign-in is in progress.
pub struct Handler {
    previous: Option<platform::Previous>,
}

impl Handler {
    /// Makes this executable the `slack://` handler. `None` where the
    /// platform cannot do that at run time (macOS): the link is pasted.
    pub fn register() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        match platform::register(&exe) {
            Ok(previous) => Some(Self { previous: Some(previous) }),
            Err(error) => {
                log::warn!("registering slack:// handler: {error}");
                None
            }
        }
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take()
            && let Err(error) = platform::restore(previous)
        {
            log::warn!("restoring slack:// handler: {error}");
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const KEY: &str = r"Software\Classes\slack";

    /// The per-user registration that was there, if any.
    pub struct Previous(Option<(String, String)>);

    pub fn register(exe: &Path) -> std::io::Result<Previous> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let previous = hkcu.open_subkey(KEY).ok().and_then(|key| {
            let name: String = key.get_value("").ok()?;
            let command: String = key.open_subkey(r"shell\open\command").ok()?.get_value("").ok()?;
            Some((name, command))
        });
        write(&format!("\"{}\" \"%1\"", exe.display()), "URL:Slack")?;
        Ok(Previous(previous))
    }

    fn write(command: &str, name: &str) -> std::io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(KEY)?;
        key.set_value("", &name)?;
        key.set_value("URL Protocol", &"")?;
        let (open, _) = key.create_subkey(r"shell\open\command")?;
        open.set_value("", &command)
    }

    pub fn restore(previous: Previous) -> std::io::Result<()> {
        match previous.0 {
            Some((name, command)) => write(&command, &name),
            None => RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(KEY),
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const DESKTOP: &str = "rlack-signin.desktop";
    const MIME: &str = "x-scheme-handler/slack";

    /// The desktop file that handled `slack://` before, if any.
    pub struct Previous(Option<String>);

    fn applications() -> PathBuf {
        directories::BaseDirs::new()
            .map(|dirs| dirs.data_dir().join("applications"))
            .unwrap_or_else(|| PathBuf::from(".local/share/applications"))
    }

    pub fn register(exe: &Path) -> std::io::Result<Previous> {
        let previous = Command::new("xdg-mime")
            .args(["query", "default", MIME])
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|name| !name.is_empty() && name != DESKTOP);
        let dir = applications();
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join(DESKTOP),
            format!(
                "[Desktop Entry]\nType=Application\nName=rlack sign-in\nExec=\"{}\" %u\nNoDisplay=true\nMimeType={MIME};\n",
                exe.display()
            ),
        )?;
        Command::new("xdg-mime").args(["default", DESKTOP, MIME]).status()?;
        Ok(Previous(previous))
    }

    pub fn restore(previous: Previous) -> std::io::Result<()> {
        if let Some(name) = previous.0 {
            Command::new("xdg-mime").args(["default", &name, MIME]).status()?;
        }
        std::fs::remove_file(applications().join(DESKTOP))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::Path;

    /// URL schemes are declared in an app bundle's Info.plist on macOS;
    /// they cannot be claimed at run time.
    pub struct Previous;

    pub fn register(_exe: &Path) -> std::io::Result<Previous> {
        Err(std::io::Error::other("macOS takes URL schemes from the app bundle"))
    }

    pub fn restore(_previous: Previous) -> std::io::Result<()> {
        Ok(())
    }
}

