<p align="center">
  <img src="assets/app/rlack.png" alt="rlack icon" width="128" height="128">
</p>

<h1 align="center">rlack</h1>

<p align="center">
  <strong>A fast, native Slack client written in Rust.</strong>
</p>

<p align="center">
  Slack's look and feel, without a browser engine underneath.
</p>

## Same Slack, Less Weight

The official app is a browser tab in disguise. rlack draws Slack itself with
[egui](https://www.egui.rs), speaks Slack's own web protocol, and opens in a
blink.

## Features

- ⚡ Native. egui/eframe (glow), tokio and [fastframe](https://github.com/crmne/fastframe); no Electron, no webview.
- 🎨 Familiar. Slack's dark look and layout: rail, sidebar sections, unread badges, presence, day dividers, the "New" line, in your workspace's Slack theme (Aubergine, Clementine, Jade and the rest, chosen in Preferences > Appearance).
- 📣 Notifications. Desktop notifications as your Slack settings say: all new messages, only DMs, mentions and keywords, or nothing, replies in threads you follow, each conversation's own choice, mutes and Do Not Disturb. Click one to open its conversation. Preferences (your avatar menu, or Ctrl+, / ⌘,) changes them, shared with Slack's other apps.
- ✍️ Rich text. Bold, italic, code, quotes, lists, links, mentions, your system's own emoji and custom emoji, attachments and link previews, plus the "Aa" format bar and Slack's shortcuts. Messages look as you write them the way they will be sent: the marks (`*bold*`, `- item`, ` ``` `…) turn into formatting as you type them, and Ctrl+Z gives them back. People, groups and channels you mention stand out while you write.
- 📝 Drafts. What you type is kept on Slack as a draft, as the official apps keep it, and drafts from your other devices come back into their message boxes. The arrow beside the send button schedules a message, files included, for later.
- 📋 Copy and paste with formatting: bold, lists, quotes, code, links and mentions, inside rlack and to and from other programs. Ctrl+Shift+V pastes the text alone.
- 🖱️ Right-click text for Cut, Copy, Paste and Select all, or Copy on a message's selected text.
- 🧵 Threads, reactions and an emoji picker, with "Also send to #channel"; any message's thread, replies or not, can open in a window of its own with ⌘-click (Ctrl+click on Windows and Linux) on its time; ⌘W (Ctrl+W) closes it.
- 🔖 Saved: the messages you saved, opened beside the list as Slack's split view.
- 📌 Pinned messages and bookmarks in tabs under a conversation's name, to open, add, change and remove. Links to your workspace's messages open right here.
- 🪟 The window's buttons live in the top bar, as in Slack's desktop app (or keep the system title bar, from your avatar menu).
- 🧩 Apps. Their buttons, menus and date pickers work, and the forms they open show over the window, with every kind of field. Type `/` for slash commands and shortcuts; the ones for messages are in each message's More actions menu. An app's DM has its Home tab. Where only some people can post, the channel's workflows take the message box's place, and their forms post for you.
- 📎 Files. The "+" button, drag and drop, or paste: files copied in your system's file manager are attached, not their names. Upload progress, previews and an image viewer.
- ▶️ Sound and video. Audio files, clips and videos play in the conversation. A video plays without sound while the pointer is on it, a click gives it its sound, and it opens in large from there; at a quarter to twice the speed, and with a menu to download it, share it, choose its thumbnail and more. All in the formats Slack prepares for playing (H.264 and AAC); the rest open in the browser.
- 🔴 Real time. Messages, edits, reactions, typing, presence and read marks over Slack's websocket, with catch-up after reconnecting.
- 🎧 Huddles. Start one, join it or answer a call and talk from rlack, with everyone else on Slack's own apps: echo and noise taken out, mute, who is there, talking or muted, and your choice of microphone, speaker and camera. Its window shows people's cameras and the screens they share, which you can draw on when whoever shares allows it. Turn on your own camera, or share a whole screen or a single window (on Windows and macOS), where the others can draw too.
- 🔎 Search (Ctrl+K), the Directories page (people, channels, user groups), new DMs and group DMs, profiles and your status. Names are found with or without their accents.
- ⌨️ Keyboard. Alt+↑ and Alt+↓ open the conversation above or below in the sidebar, ⌘[ and ⌘] (Alt+← and Alt+→ on Windows and Linux) go back and forward.
- ℹ️ Details. Click a conversation's name for its details: a channel's, where people are added or removed and it can be archived, or a DM's person (local time, email, full profile) with muting.
- 🗂️ Your sidebar. Make, rename, order and delete sections and move conversations between them, from their right-click menus, shared with Slack's other apps. Shift+Esc marks everything as read.
- 🏢 Several workspaces at once.
- 🤖 AI agents. An optional MCP server on your computer lets an agent read conversations, threads, reactions and files, search, write drafts, mark read or unread, and send. See [AI Agents](#ai-agents).
- 🔔 Updates. rlack checks GitHub for a newer release and offers its download, to open, copy, put off or skip.

## How It Looks

![rlack showing a channel with attachments, reactions and a thread](assets/rlack-screenshot.webp)

## Download

Grab the latest build for Windows, Linux or macOS (Apple silicon and Intel)
from [GitHub Releases](https://github.com/victor141516/rlack/releases).

- **Windows**: unzip and run `rlack.exe`.
- **Linux**: untar and run `rlack`; `rlack.desktop` and `rlack.png` are included for your launcher.
- **macOS**: unzip and move `Rlack.app` to Applications. It needs macOS 12.3 or newer. The app is ad-hoc signed, so the first time right-click it and choose **Open**. To share your screen, allow it in System Settings › Privacy & Security › Screen Recording and open it again.

## Signing In

Type your workspace's address and rlack opens Slack's own sign-in page in your
browser, so any method your workspace allows works (Google, SSO, email code,
password, 2FA). When the page asks to open the Slack app, allow it: during the
sign-in rlack is the `slack://` handler (a per-user registry entry on Windows,
an `xdg-mime` default on Linux; the previous handler is put back afterwards).
On macOS, or if the browser can't open the app, paste the `slack://` link
instead. "Advanced" takes a token and `d` cookie by hand. rlack gets a session
of its own, so the browser stays signed in.

Sessions are saved in your config folder:

| OS | Path |
|---|---|
| Windows | `%APPDATA%\victor141516\rlack\config\workspaces.json` |
| Linux | `~/.config/rlack/workspaces.json` |
| macOS | `~/Library/Application Support/com.victor141516.rlack/workspaces.json` |

## AI Agents

While rlack runs, an AI agent on the same computer can use your open workspaces through [MCP](https://modelcontextprotocol.io). Turn it on in Preferences > AI agents, then "Copy instructions for your agent" and paste them to yours (Claude Code, Codex, OpenCode or any other): they tell it how to set itself up. To do it yourself, the server speaks Streamable HTTP at `http://127.0.0.1:47525/mcp` and takes the token as an `Authorization: Bearer` header.

Its tools come in three kinds, which each one states:

- **Read**: conversations, threads, reactions, pins, bookmarks, files, people, search. Nothing is marked read.
- **Reversible**: only you see it and it can be undone. Drafts, read and unread, Saved, stars, sidebar sections, closing a DM, following a thread.
- **Lasting**: others see it, or it can't be undone. Sending, editing, deleting, forwarding, reacting, scheduling, pinning, bookmarks, managing a channel and who is in it, running an app's command, marking everything read.

Agents are told to leave what they write as a draft for you to send, and to use a lasting tool only when you explicitly ask for it, quoting your words; without them the tool refuses. rlack can't check that the quote is true, so an agent that ignores its instructions can still send. Settings, your status and notifications are not exposed.

The agent acts as you, and so does anyone who has the token: "New token" revokes it.

## Building

```sh
cargo run --release
```

Rust 1.98 is pinned in `rust-toolchain.toml` (fastframe needs it). On Linux
install the usual windowing and TLS headers first (`libssl-dev`,
`libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libgl1-mesa-dev`,
`libfontconfig1-dev`, `libasound2-dev`). Huddles need CMake and
[LLVM](https://llvm.org)'s libclang to build, and Xcode on macOS. With
[NASM](https://nasm.us) installed, videos take several times less work to play
and to send. Pushing a `v*` tag builds and publishes a release for every
platform.

For development, `RLACK_SNAPSHOT=out.png` saves a picture of the window once
the conversation has loaded and exits, without taking the keyboard focus:

```sh
RLACK_SNAPSHOT=out.png RLACK_CHANNEL=general RLACK_SIZE=1400x900 cargo run
```

See `src/snapshot.rs` for the other `RLACK_*` settings (threads, drafts, the
format bar, attachments, a message's hover toolbar with `RLACK_HOVER=<ts>`, a
thread in a window of its own with `RLACK_THREAD_WINDOW=<ts>`,
and views such as `RLACK_SHOW=files`, `RLACK_SHOW=browse` / `people` /
`groups` (the Directories page), `RLACK_SHOW=more:<ts>` or
`RLACK_SHOW=forward:<ts>`).

## Note

rlack is an unofficial client and is not affiliated with Slack. It uses the
same web protocol as the app.slack.com tab, with your own session. Huddles rest
on what [slaq](https://github.com/DangerBlack/slaq) found out of theirs. Lato (OFL),
Noto Color Emoji (OFL) and Lucide icons (ISC) are bundled; their licences are
in `assets/`.
