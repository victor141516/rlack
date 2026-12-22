//! Desktop notifications in the platform's own way: Windows' toasts under
//! rlack's name and icon, Notification Center on a Mac, the desktop's
//! notification server over D-Bus elsewhere. Clicking one brings rlack
//! forward on its conversation.
//!
//! They go out from a thread of their own, so the interface never waits on
//! the platform; clicks come back through [`Notifier::clicked`].

use std::sync::mpsc;

/// A new message's notification.
pub struct Notice {
    pub title: String,
    pub body: String,
    /// The platform's notification sound plays with it.
    pub sound: bool,
    pub target: Target,
}

/// What a notification opens: a conversation (and thread) of a workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub team: String,
    pub channel: String,
    pub thread_ts: Option<String>,
}

pub struct Notifier {
    notices: mpsc::Sender<Notice>,
    clicks: mpsc::Receiver<Target>,
}

impl Notifier {
    pub fn start(ctx: egui::Context) -> Self {
        let (notices, incoming) = mpsc::channel::<Notice>();
        let (clicked, clicks) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("notifications".into()).spawn(move || {
            platform::setup();
            for notice in incoming {
                let clicked = clicked.clone();
                let ctx = ctx.clone();
                let target = notice.target.clone();
                platform::show(&notice, move || {
                    if clicked.send(target.clone()).is_ok() {
                        ctx.request_repaint();
                    }
                });
            }
        });
        if let Err(error) = spawned {
            log::warn!("notifications: {error}");
        }
        Self { notices, clicks }
    }

    pub fn show(&self, notice: Notice) {
        let _ = self.notices.send(notice);
    }

    /// A notification clicked since the last frame.
    pub fn clicked(&self) -> Option<Target> {
        self.clicks.try_recv().ok()
    }
}

#[cfg(windows)]
mod platform {
    use tauri_winrt_notification::{Sound, Toast};

    /// rlack's AppUserModelID: Windows names and draws its toasts by it.
    const APP_ID: &str = "com.victor141516.rlack";

    /// Registers [`APP_ID`] for the current user with rlack's name and
    /// icon, which an installed app's shortcut would otherwise give.
    pub fn setup() {
        let icon = crate::auth::config_dir().join("rlack.png");
        let written = std::fs::create_dir_all(crate::auth::config_dir())
            .and_then(|()| std::fs::write(&icon, include_bytes!("../assets/app/rlack.png")));
        if let Err(error) = written {
            log::warn!("notifications: writing the icon: {error}");
        }
        let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
        let registered = key.and_then(|(key, _)| {
            key.set_value("DisplayName", &"rlack")?;
            key.set_value("IconUri", &icon.to_string_lossy().into_owned())
        });
        if let Err(error) = registered {
            log::warn!("notifications: registering rlack: {error}");
        }
    }

    pub fn show(notice: &super::Notice, clicked: impl Fn() + Send + 'static) {
        let shown = Toast::new(APP_ID)
            .title(&notice.title)
            .text1(&notice.body)
            .sound(notice.sound.then_some(Sound::Default))
            .on_activated(move |_| {
                clicked();
                Ok(())
            })
            .show();
        if let Err(error) = shown {
            log::warn!("notification: {error}");
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use mac_notification_sys::{Notification, NotificationResponse, Sound};

    /// The app bundle's identifier (packaging/macos/Info.plist), which
    /// Notification Center shows the notifications under.
    pub fn setup() {
        if let Err(error) = mac_notification_sys::set_application("com.victor141516.rlack") {
            log::warn!("notifications: {error}");
        }
    }

    pub fn show(notice: &super::Notice, clicked: impl Fn() + Send + 'static) {
        let (title, body, sound) = (notice.title.clone(), notice.body.clone(), notice.sound);
        // Waiting for the click blocks, so each waits on a thread of its own.
        std::thread::spawn(move || {
            let mut notification = Notification::new();
            notification.title(&title).message(&body).wait_for_click(true);
            if sound {
                notification.sound(Sound::Default);
            }
            match notification.send() {
                Ok(NotificationResponse::Click) => clicked(),
                Ok(_) => {}
                Err(error) => log::warn!("notification: {error}"),
            }
        });
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use notify_rust::{Hint, Notification};

    pub fn setup() {}

    pub fn show(notice: &super::Notice, clicked: impl Fn() + Send + 'static) {
        let mut notification = Notification::new();
        notification
            .appname("rlack")
            .summary(&notice.title)
            .body(&notice.body)
            .icon("rlack")
            .hint(Hint::DesktopEntry("rlack".into()))
            .action("default", "Open");
        if notice.sound {
            notification.hint(Hint::SoundName("message-new-instant".into()));
        } else {
            notification.hint(Hint::SuppressSound(true));
        }
        match notification.show() {
            // Waiting for the click blocks, so each waits on a thread of its own.
            Ok(handle) => {
                std::thread::spawn(move || {
                    handle.wait_for_action(|action| {
                        if action == "default" {
                            clicked();
                        }
                    });
                });
            }
            Err(error) => log::warn!("notification: {error}"),
        }
    }
}
