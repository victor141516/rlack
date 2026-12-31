//! Slack's dark look: colours measured from the web client, the window
//! and sidebar in the workspace's Slack theme (Aubergine unless chosen),
//! Lato (Slack's typeface) at its weights, Lucide icons and the egui style.

use std::sync::{Arc, PoisonError, RwLock};

use egui::{Color32, CornerRadius, FontData, FontFamily, FontId, Stroke, Vec2};

mod presets;
pub use presets::PRESETS;

// --- The theme's colours

/// What a Slack theme colours in the dark look: the window around the
/// panes, the sidebar, its selected row and badges, and the search box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub window_top: Color32,
    pub window_bottom: Color32,
    pub sidebar: Color32,
    pub sidebar_text: Color32,
    pub sidebar_text_strong: Color32,
    pub selected: Color32,
    pub selected_text: Color32,
    pub badge: Color32,
    pub badge_text: Color32,
    /// The hairline between groups of sidebar rows.
    pub divider: Color32,
    pub rail_text: Color32,
    pub search_bg: Color32,
    pub search_text: Color32,
    pub container_border: Color32,
}

/// A theme Slack offers, under its group in Preferences.
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub group: Group,
    /// The `ia_theme` preference Slack keeps for it.
    pub value: &'static str,
    pub chrome: Chrome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    SingleColor,
    VisionAssistive,
    FunAndNew,
    UpdatedClassics,
}

pub const GROUPS: [Group; 4] = [Group::SingleColor, Group::VisionAssistive, Group::FunAndNew, Group::UpdatedClassics];

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::SingleColor => "Single color",
            Group::VisionAssistive => "Vision assistive",
            Group::FunAndNew => "Fun and new",
            Group::UpdatedClassics => "Updated classics",
        }
    }
}

static CHROME: RwLock<Chrome> = RwLock::new(PRESETS[0].chrome);

/// The colours of the theme on screen.
pub fn chrome() -> Chrome {
    *CHROME.read().unwrap_or_else(PoisonError::into_inner)
}

/// The theme an `ia_theme` preference names: the preset with its colours,
/// Aubergine (Slack's default) for none or a custom one.
pub fn preset_of(ia_theme: &str) -> &'static Preset {
    let colours = |value: &serde_json::Value| {
        ["primary", "highlight1", "highlight2", "important"].map(|name| {
            let colour = &value[name];
            (colour["palette"].as_str().map(str::to_owned), colour["custom"].as_str().map(str::to_lowercase))
        })
    };
    let Ok(wanted) = serde_json::from_str::<serde_json::Value>(ia_theme) else { return &PRESETS[0] };
    let wanted = colours(&wanted);
    PRESETS
        .iter()
        .find(|preset| {
            serde_json::from_str::<serde_json::Value>(preset.value).is_ok_and(|value| colours(&value) == wanted)
        })
        .unwrap_or(&PRESETS[0])
}

/// Paints the workspace's theme from now on; whether its colours changed.
pub fn use_theme(ia_theme: &str) -> bool {
    let chrome = preset_of(ia_theme).chrome;
    let mut current = CHROME.write().unwrap_or_else(PoisonError::into_inner);
    let changed = *current != chrome;
    *current = chrome;
    changed
}

// --- Colours, sampled from app.slack.com in the dark look.

pub const SIDEBAR_HOVER: Color32 = Color32::from_rgba_premultiplied(14, 14, 14, 14);
pub const RAIL_TILE: Color32 = Color32::from_rgba_premultiplied(48, 48, 48, 48);

pub const MAIN_BG: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x21);
pub const MESSAGE_HOVER: Color32 = Color32::from_rgb(0x22, 0x25, 0x29);
pub const MESSAGE_HIGHLIGHT: Color32 = Color32::from_rgb(0x2d, 0x26, 0x10);
pub const TEXT: Color32 = Color32::from_rgb(0xd1, 0xd2, 0xd3);
pub const TEXT_STRONG: Color32 = Color32::from_rgb(0xf8, 0xf8, 0xf8);
pub const MUTED: Color32 = Color32::from_rgb(0xab, 0xab, 0xad);
pub const PLACEHOLDER: Color32 = Color32::from_rgb(0x9a, 0x9b, 0x9e);
pub const DIVIDER: Color32 = Color32::from_rgb(0x35, 0x37, 0x3b);
pub const BORDER: Color32 = Color32::from_rgb(0x56, 0x58, 0x56);
pub const BORDER_SOFT: Color32 = Color32::from_rgb(0x3b, 0x3d, 0x40);
// Mentions, code and quotes as the web client's CSS draws them; the
// translucent fills are flattened over `MAIN_BG`.
pub const LINK: Color32 = Color32::from_rgb(0x2b, 0xa5, 0xce);
pub const MENTION_BG: Color32 = Color32::from_rgb(0x14, 0x2f, 0x3e);
pub const MENTION_SELF_BG: Color32 = Color32::from_rgb(0x32, 0x2c, 0x1b);
pub const MENTION_SELF: Color32 = Color32::from_rgb(0xde, 0xa7, 0x00);
/// A starred conversation's star (Slack's yellow).
pub const STAR: Color32 = Color32::from_rgb(0xec, 0xb2, 0x2e);
pub const CODE: Color32 = Color32::from_rgb(0xe8, 0x91, 0x2d);
pub const CODE_BG: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x21);
pub const CODE_BORDER: Color32 = Color32::from_rgb(0x36, 0x39, 0x3e);
pub const QUOTE_BAR: Color32 = Color32::from_rgb(0xb9, 0xba, 0xbd);
/// Attachment and context text, a step quieter than the body.
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xb9, 0xba, 0xbd);
pub const BUTTON_BORDER: Color32 = Color32::from_rgb(0x49, 0x4c, 0x51);
pub const BUTTON_DISABLED_BG: Color32 = Color32::from_rgb(0x21, 0x24, 0x28);
pub const COMPOSER_BG: Color32 = Color32::from_rgb(0x22, 0x25, 0x28);
// Mentions being written: the same fills over `COMPOSER_BG`.
pub const COMPOSER_MENTION_BG: Color32 = Color32::from_rgb(0x1a, 0x35, 0x44);
pub const COMPOSER_MENTION_SELF_BG: Color32 = Color32::from_rgb(0x39, 0x33, 0x21);
pub const SEND: Color32 = Color32::from_rgb(0x00, 0x7a, 0x5a);
pub const REACTION_BG: Color32 = Color32::from_rgb(0x27, 0x2a, 0x2e);
pub const REACTION_MINE_BG: Color32 = Color32::from_rgb(0x1a, 0x3a, 0x52);
pub const REACTION_MINE_TEXT: Color32 = Color32::from_rgb(0xd3, 0xec, 0xf8);
pub const PRESENCE: Color32 = Color32::from_rgb(0x2b, 0xac, 0x76);
pub const DANGER: Color32 = Color32::from_rgb(0xe0, 0x1e, 0x5a);
pub const POPUP_BG: Color32 = Color32::from_rgb(0x22, 0x25, 0x29);
/// A menu row under the pointer (Slack's blue).
pub const MENU_HOVER: Color32 = Color32::from_rgb(0x12, 0x64, 0xa3);
/// The bar announcing new messages above the view.
pub const NEW_MESSAGES: Color32 = Color32::from_rgb(0x1d, 0x9b, 0xd1);
/// The chosen row of the composer's suggestions.
pub const SUGGESTION_SELECTED: Color32 = Color32::from_rgb(0x35, 0x37, 0x3b);
/// Behind the words a message search matched.
pub const SEARCH_HIGHLIGHT: Color32 = Color32::from_rgb(0x5c, 0x4a, 0x14);
/// Behind a message you saved: Slack's blue at 8% over `MAIN_BG`.
pub const SAVED_BG: Color32 = Color32::from_rgb(0x1a, 0x27, 0x2f);
/// Behind a pinned message: Slack's yellow at 6% over `MAIN_BG`.
pub const PINNED_BG: Color32 = Color32::from_rgb(0x27, 0x26, 0x22);
/// A Saved view item under the pointer, and the one open beside the list.
pub const SAVED_ITEM_HOVER: Color32 = Color32::from_rgb(0x2d, 0x2f, 0x32);
pub const SAVED_ITEM_OPEN: Color32 = Color32::from_rgb(0x32, 0x2d, 0x22);
/// The Saved view's empty bookmark: Slack's lavender.
pub const SAVED_EMPTY: Color32 = Color32::from_rgb(0xd3, 0xbb, 0xde);
/// The tiles of Slack's file icons, by kind.
pub const FILE_PDF: Color32 = Color32::from_rgb(0xe2, 0x37, 0x3f);
pub const FILE_DOC: Color32 = Color32::from_rgb(0x1d, 0x6a, 0xa8);
pub const FILE_SHEET: Color32 = Color32::from_rgb(0x2b, 0xac, 0x76);
pub const FILE_SLIDES: Color32 = Color32::from_rgb(0xe8, 0x91, 0x2d);
pub const FILE_ARCHIVE: Color32 = Color32::from_rgb(0x8d, 0x6e, 0x4c);
pub const FILE_CODE: Color32 = Color32::from_rgb(0x61, 0x60, 0x61);
pub const FILE_MEDIA: Color32 = Color32::from_rgb(0x7c, 0x3a, 0xa8);
/// Behind the picture viewer.
pub const BACKDROP: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 225);

// --- Fonts

const LATO_REGULAR: &[u8] = include_bytes!("../assets/fonts/Lato-Regular.ttf");
const LATO_BOLD: &[u8] = include_bytes!("../assets/fonts/Lato-Bold.ttf");
const LATO_BLACK: &[u8] = include_bytes!("../assets/fonts/Lato-Black.ttf");
const LATO_ITALIC: &[u8] = include_bytes!("../assets/fonts/Lato-Italic.ttf");
const LATO_BOLD_ITALIC: &[u8] = include_bytes!("../assets/fonts/Lato-BoldItalic.ttf");
const NOTO_EMOJI: &[u8] = include_bytes!("../assets/fonts/Noto-COLRv1.ttf");

fn family(name: &'static str) -> FontFamily {
    FontFamily::Name(name.into())
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, family("lato-bold"))
}

/// Lato Black (900): Slack's names and titles.
pub fn black(size: f32) -> FontId {
    FontId::new(size, family("lato-black"))
}

pub fn italic(size: f32) -> FontId {
    FontId::new(size, family("lato-italic"))
}

pub fn bold_italic(size: f32) -> FontId {
    FontId::new(size, family("lato-bold-italic"))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Lato at every weight Slack draws, in front of the platform's interface
/// face and the installed fallbacks for other scripts (fastframe-fonts);
/// code in the platform's monospace face; hinting as the desktop asks.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = fastframe_fonts::FontSetup::default()
        .weights(&[fastframe_fonts::Weight::Regular])
        .monospace(fastframe_fonts::Monospace::System)
        .definitions();
    let faces = [
        ("lato", LATO_REGULAR),
        ("lato-bold", LATO_BOLD),
        ("lato-black", LATO_BLACK),
        ("lato-italic", LATO_ITALIC),
        ("lato-bold-italic", LATO_BOLD_ITALIC),
    ];
    let behind: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        if name == "lato" {
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, name.to_owned());
        } else {
            let mut list = vec![name.to_owned()];
            list.extend(behind.iter().cloned());
            fonts.families.insert(FontFamily::Name(name.into()), list);
        }
    }
    let rendering = fastframe_text::detect();
    rendering.apply_to(&mut fonts);
    ctx.set_fonts(fonts);
}

/// The platform's own emoji (Apple's, Segoe UI Emoji, the desktop's emoji
/// font), with Google's bundled for what they lack, painted over every
/// egui text by fastframe-emoji.
pub fn install_emoji(ctx: &egui::Context) {
    fastframe_emoji::EmojiSetup::default()
        .bundled(NOTO_EMOJI)
        .install();
    std::thread::spawn(fastframe_emoji::warm_up);
    ctx.add_plugin(fastframe_emoji::EmojiPlugin::default());
}

// --- Icons

fastframe_icons::icons! {
    /// Every icon the interface draws (Lucide, ISC).
    pub enum Icon {
        prefix: "rlack-icon-",
        directory: "../assets/icons/",
        Hash => "hash",
        Lock => "lock",
        House => "house",
        Messages => "messages-square",
        MessageCircle => "message-circle",
        Bell => "bell",
        BellOff => "bell-off",
        BellRing => "bell-ring",
        Files => "files",
        Ellipsis => "ellipsis",
        EllipsisVertical => "ellipsis-vertical",
        Plus => "plus",
        Search => "search",
        ChevronDown => "chevron-down",
        ChevronRight => "chevron-right",
        Compose => "square-pen",
        Star => "star",
        Headphones => "headphones",
        UserPlus => "user-plus",
        Close => "x",
        AddReaction => "smile-plus",
        Thread => "message-square-text",
        Forward => "forward",
        Send => "send-horizontal",
        At => "at-sign",
        Paperclip => "paperclip",
        Smile => "smile",
        Format => "type",
        ArrowLeft => "arrow-left",
        ArrowRight => "arrow-right",
        Clock => "clock",
        Help => "circle-help",
        Pencil => "pencil",
        Trash => "trash-2",
        Check => "check",
        LogOut => "log-out",
        Settings => "settings",
        Users => "users",
        File => "file",
        Download => "download",
        ExternalLink => "external-link",
        Bookmark => "bookmark",
        BookmarkFilled => "bookmark-filled",
        Reminder => "alarm-clock",
        Mic => "mic",
        MicOff => "mic-off",
        Enlarge => "maximize-2",
        VideoOff => "video-off",
        ShareScreen => "monitor-up",
        Video => "video",
        ArrowUp => "arrow-up",
        Bold => "bold",
        Italic => "italic",
        Strike => "strikethrough",
        Link => "link",
        OrderedList => "list-ordered",
        BulletedList => "list",
        Quote => "text-quote",
        Code => "code",
        CodeBlock => "square-code",
        FileText => "file-text",
        FileCode => "file-code",
        FileArchive => "file-archive",
        FileSheet => "file-spreadsheet",
        FileImage => "file-image",
        FileVideo => "file-video",
        FileAudio => "file-audio",
        Slides => "presentation",
        ChannelsSection => "square-hash",
        StarFilled => "star-filled",
        Copy => "copy",
        Megaphone => "megaphone",
        Leaf => "leaf",
        Hamburger => "hamburger",
        Plane => "plane",
        Volleyball => "volleyball",
        Lightbulb => "lightbulb",
        Heart => "heart",
        Flag => "flag",
        Sparkles => "sparkles",
        AppsSection => "apps-grid",
        Unreads => "message-square-dot",
        Canvas => "sticky-note",
        SlackList => "list-todo",
        Mail => "mail",
        Phone => "phone",
        Archive => "archive",
        Eraser => "eraser",
        CleanUp => "brush-cleaning",
        SplitView => "columns-2",
        Paintbrush => "paintbrush",
        Eye => "eye",
        Pin => "pin",
        Folder => "folder",
        Play => "play",
        Pause => "pause",
        Volume => "volume-2",
        Muted => "volume-x",
    }
}

// --- Style

/// rlack's icon, for each window.
pub fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/app/rlack.png")).expect("the bundled icon is a valid PNG")
}

pub fn install(ctx: &egui::Context, images: &crate::images::RemoteImages) {
    install_fonts(ctx);
    install_emoji(ctx);
    egui_extras::install_image_loaders(ctx);
    images.install(ctx);
    fastframe_icons::install::<Icon>(ctx);
    fastframe_titlebar::install(ctx);
    apply_style(ctx);
}

fn apply_style(ctx: &egui::Context) {
    let mut style = (*ctx.global_style()).clone();
    let mut visuals = egui::Visuals::dark();
    fastframe_text::detect().apply_to_visuals(&mut visuals);
    visuals.panel_fill = MAIN_BG;
    visuals.window_fill = POPUP_BG;
    visuals.extreme_bg_color = COMPOSER_BG;
    visuals.faint_bg_color = MESSAGE_HOVER;
    visuals.override_text_color = None;
    visuals.hyperlink_color = LINK;
    visuals.selection.bg_fill = Color32::from_rgb(0x1d, 0x4e, 0x6e);
    visuals.selection.stroke = Stroke::new(1.0, TEXT_STRONG);
    visuals.window_stroke = Stroke::new(1.0, BORDER_SOFT);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.text_cursor.stroke = Stroke::new(1.5, TEXT_STRONG);
    let corner = CornerRadius::same(6);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = corner;
        widget.expansion = 0.0;
    }
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, DIVIDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.bg_fill = REACTION_BG;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    // Outlines checkboxes and text fields on the dark panels.
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
    visuals.widgets.hovered.bg_fill = MESSAGE_HOVER;
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2c, 0x2f, 0x33);
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
    visuals.widgets.active.bg_fill = Color32::from_rgb(0x33, 0x36, 0x3a);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x33, 0x36, 0x3a);
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    visuals.window_shadow = visuals.popup_shadow;
    style.visuals = visuals;

    use egui::TextStyle;
    style.text_styles = [
        (TextStyle::Small, regular(12.0)),
        (TextStyle::Body, regular(15.0)),
        (TextStyle::Button, regular(15.0)),
        (TextStyle::Heading, black(22.0)),
        (TextStyle::Monospace, mono(13.0)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(8.0, 4.0);
    style.spacing.button_padding = Vec2::new(8.0, 4.0);
    style.spacing.interact_size = Vec2::new(24.0, 24.0);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 8.0,
        floating_width: 6.0,
        floating_allocated_width: 0.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 2.0,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.0,
        active_background_opacity: 0.0,
        active_handle_opacity: 0.5,
        interact_handle_opacity: 0.8,
        foreground_color: true,
        ..egui::style::ScrollStyle::floating()
    };
    style.interaction.selectable_labels = false;
    style.interaction.tooltip_delay = 0.35;
    style.animation_time = 0.1;
    style.url_in_tooltip = false;
    ctx.set_global_style(style);
}

/// A vertical gradient filling `rect`.
pub fn gradient(painter: &egui::Painter, rect: egui::Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}

/// The colour of an avatar's initial when the picture has not arrived.
pub fn initial_color(key: &str) -> Color32 {
    const PALETTE: [Color32; 6] = [
        Color32::from_rgb(0x4a, 0x15, 0x4b),
        Color32::from_rgb(0x2b, 0x5c, 0x89),
        Color32::from_rgb(0x2e, 0x7d, 0x5b),
        Color32::from_rgb(0x9e, 0x3a, 0x2f),
        Color32::from_rgb(0x8a, 0x6d, 0x1f),
        Color32::from_rgb(0x55, 0x3b, 0x8c),
    ];
    let hash = key.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(u32::from(b)));
    PALETTE[hash as usize % PALETTE.len()]
}
