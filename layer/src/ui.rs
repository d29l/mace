//! The panel: a dock at the bottom of the game with one icon per page (you and
//! this server, the server list, recent games, alts, plugins) and a few that act
//! at once (rejoin, copy the link, Mace Settings), its pages, and toasts.
//! Everything shown comes from Mace; every button is a request to Mace (or a
//! copy to the clipboard, done right here).
//!
//! The open page's icon shows its name, and the page stands over it. A dot
//! under an icon: something in there is on. The dock is dragged by the white
//! bar at its top, or by any icon, and snaps back near its usual place. The game
//! goes on around it: only clicks on the panel's own things are the panel's. A
//! click on the white bar (or the panel's key) folds it away, and nothing else
//! does; it comes back with the page it had.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, Sense, Ui as EUi, pos2, vec2};
use mace_proto::{Account, Config, Game, Menu, Pin, PluginButton, PublicServer, ServerPage, Sort, State, Theme, ToMace};

use crate::client::{self, Avatar};

#[path = "blocks.rs"]
mod blocks;

/// The bar's height, and how far it's off the bottom edge (points).
pub const BAR_HEIGHT: f32 = 56.0;
pub const BAR_BOTTOM: f32 = 12.0;
/// The corners of the bar and the pages, and of everything on them.
const RADIUS: u8 = 20;
const INNER_RADIUS: u8 = 10;
/// An icon's room along the bar, and the bar's ends.
const ITEM: f32 = 48.0;
const MARGIN: f32 = 6.0;
/// How far a page stands off the bar, and the tallest it gets.
const PAGE_GAP: f32 = 10.0;
const PAGE_HEIGHT: f32 = 500.0;
/// Toasts' distance from the top.
const TOAST_TOP: f32 = 12.0;
/// How long things take to slide into a new shape, in seconds.
const SLIDE: f64 = 0.12;
/// Let go this close to its usual place, the bar goes back there.
const SNAP: f32 = 28.0;
/// The most time between the two clicks of a double click.
const DOUBLE_CLICK: f64 = 0.35;
/// The pin that says where the bar was dragged to (its middle and its top, as parts of the screen).
const BAR_PIN: &str = "bar";
/// How long a toast stays, in seconds.
const TOAST_SECONDS: f32 = 4.5;
/// How long a page of servers may take before it counts as lost.
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);
/// After a page couldn't be had, how long until it's asked for again.
const PAGE_RETRY: Duration = Duration::from_secs(5);

pub enum Action {
    Close,
    Copy(String),
    Send(ToMace),
}

/// What Mace has told the panel, as of this frame.
pub struct Snapshot {
    pub connected: bool,
    pub config: Option<Config>,
    pub state: Option<Arc<State>>,
    pub avatars: HashMap<String, Avatar>,
    pub pages: Vec<ServerPage>,
    pub done: Vec<(u64, bool, String)>,
    pub toasts: Vec<(String, String)>,
    pub plugins: Vec<PluginButton>,
    pub menus: HashMap<(String, String), (Arc<Menu>, std::time::Instant)>,
    pub copies: Vec<String>,
    pub close: bool,
}

impl Snapshot {
    pub fn take() -> Snapshot {
        client::with(|d| Snapshot {
            connected: d.connected,
            config: d.config.clone(),
            state: d.state.clone(),
            avatars: d.avatars.clone(),
            pages: std::mem::take(&mut d.pages),
            done: std::mem::take(&mut d.done),
            toasts: std::mem::take(&mut d.toasts),
            plugins: d.plugins.clone(),
            menus: d.menus.clone(),
            copies: std::mem::take(&mut d.copies),
            close: std::mem::take(&mut d.close),
        })
    }

    fn me(&self) -> Option<Account> {
        let me = &self.config.as_ref()?.me;
        self.state.as_ref()?.accounts.iter().find(|a| &a.id == me).cloned()
    }
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert("regular".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../fonts/NotoSans-Regular.ttf"))));
    fonts.font_data.insert("bold".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../fonts/NotoSans-Bold.ttf"))));
    fonts.families.insert(FontFamily::Proportional, vec!["regular".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["regular".into()]);
    fonts.families.insert(FontFamily::Name("bold".into()), vec!["bold".into(), "regular".into()]);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        style.visuals = egui::Visuals::dark();
        style.visuals.window_shadow = egui::Shadow::NONE;
        style.visuals.popup_shadow = egui::Shadow::NONE;
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.scroll.bar_width = 4.0;
        style.spacing.scroll.floating = true;
        // a tooltip takes a moment; once one has shown, the next along the bar shows at once
        style.interaction.tooltip_delay = 0.45;
        style.interaction.tooltip_grace_time = 0.5;
        style.visuals.menu_corner_radius = CornerRadius::same(INNER_RADIUS);
        style.visuals.window_stroke = egui::Stroke::NONE;
        style.spacing.menu_margin = egui::Margin::symmetric(10, 7);
    });
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn color(hex: &str) -> Color32 {
    let hex = hex.trim_start_matches('#');
    let v = u32::from_str_radix(hex.get(..6).unwrap_or("808080"), 16).unwrap_or(0x808080);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// `to`, eased into from whatever it was before (the first time: at once).
fn tween(ctx: &egui::Context, id: egui::Id, to: f32, seconds: f64) -> f32 {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        let (from, target, start) = d.get_temp_mut_or_insert_with(id, || (to, to, now - seconds));
        let at = |from: f32, to: f32, start: f64| from + (to - from) * ease(((now - start) / seconds) as f32);
        if *target != to {
            *from = at(*from, *target, *start);
            *target = to;
            *start = now;
        }
        at(*from, *target, *start)
    })
}

/// Where the pointer goes when the game gives it up: the middle of the bar, as last drawn.
static BAR_AT: std::sync::Mutex<Option<egui::Pos2>> = std::sync::Mutex::new(None);

pub fn pointer_home(width: f32, height: f32) -> (f32, f32) {
    let at = BAR_AT.lock().unwrap().unwrap_or(pos2(width / 2.0, height - BAR_BOTTOM - BAR_HEIGHT / 2.0));
    (at.x.clamp(0.0, width), at.y.clamp(0.0, height))
}

/// The white bar things are dragged by, `width` wide; `bend` (points) pulls its middle down, or up below 0.
fn handle(painter: &egui::Painter, at: egui::Pos2, width: f32, bend: f32, ink: Color32) {
    if bend.abs() < 0.3 {
        painter.rect_filled(Rect::from_center_size(at, vec2(width, 5.0)), CornerRadius::same(3), ink);
        return;
    }
    let (left, right) = (pos2(at.x - width / 2.0 + 2.5, at.y - bend / 2.0), pos2(at.x + width / 2.0 - 2.5, at.y - bend / 2.0));
    let middle = pos2(at.x, at.y + bend / 2.0);
    for (a, b) in [(left, middle), (middle, right)] {
        painter.line_segment([a, b], egui::Stroke::new(5.0, ink));
    }
    for end in [left, middle, right] {
        painter.circle_filled(end, 2.2, ink);
    }
}

/// A tooltip at the pointer.
fn tip(response: Response, text: &str) -> Response {
    response.on_hover_text_at_pointer(egui::RichText::new(text).font(bold(13.0)))
}

/// What a row lies on.
fn row_back(ui: &EUi, c: Colors, rect: Rect, hovered: bool) {
    ui.painter().rect_filled(rect, CornerRadius::same(INNER_RADIUS), if hovered { c.hover } else { c.surface });
}

/// What lifts the bar, menus and toasts off the game, instead of a border.
fn shadow() -> egui::Shadow {
    egui::Shadow { offset: [0, 5], blur: 22, spread: 2, color: Color32::from_black_alpha(130) }
}

/// One line of text, cut with "…" to fit `width`.
fn line(painter: &egui::Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true,
                                          overflow_character: Some('…') };
    painter.layout_job(job)
}

/// A title at `size` over a quieter line, centred on `mid`, from `x`, at most
/// `width` wide. Drawn, not laid out as widgets: nothing in it takes the
/// pointer from the row it's on.
#[allow(clippy::too_many_arguments)]
fn two_lines_at(painter: &egui::Painter, c: Colors, x: f32, mid: f32, width: f32, title: &str, below: &str, size: f32) {
    let top = line(painter, title, bold(size), c.text, width);
    if below.is_empty() {
        painter.galley(pos2(x, mid - top.size().y / 2.0), top, c.text);
        return;
    }
    let sub = line(painter, below, regular(12.5), c.subtext, width);
    let total = top.size().y + 2.0 + sub.size().y;
    let y = mid - total / 2.0;
    let height = top.size().y;
    painter.galley(pos2(x, y), top, c.text);
    painter.galley(pos2(x, y + height + 2.0), sub, c.subtext);
}

/// The theme as colours.
#[derive(Clone, Copy, PartialEq)]
struct Colors {
    /// The top of a page: darker than what its rows lie on.
    head: Color32,
    background: Color32,
    surface: Color32,
    hover: Color32,
    text: Color32,
    subtext: Color32,
    accent: Color32,
    on_accent: Color32,
    danger: Color32,
}

impl Colors {
    fn of(t: &Theme) -> Colors {
        Colors {
            head: color(&t.background).lerp_to_gamma(Color32::BLACK, 0.5),
            background: color(&t.background), surface: color(&t.surface), hover: color(&t.surface_hover),
            text: color(&t.text), subtext: color(&t.subtext), accent: color(&t.accent),
            on_accent: color(&t.on_accent), danger: color(&t.danger),
        }
    }
}

/// Material Symbols, rounded and filled, at the weight of the text (Noto Sans):
/// `dev/icons.sh` makes them, and layer/icons/README.md says whose they are.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Icon {
    Refresh,
    Link,
    Servers,
    /// A controller with a history clock: recent games.
    Games,
    /// A controller: a game without its own picture.
    Game,
    Alts,
    Settings,
    Close,
    Focus,
    Volume,
    Muted,
    /// One of the icons a plugin can name (`mace_proto::ICONS`).
    Named(&'static str),
    /// A plugin's own picture, drawn as a mask in the ink's colour.
    Picture(egui::TextureId),
}


/// The icons a plugin can name, by that name.
macro_rules! named_icons {
    ($($name:literal,)*) => {
        fn named_coverage(name: &str) -> Option<&'static [u8]> {
            match name {
                $($name => Some(include_bytes!(concat!("../icons/", $name, ".a8"))),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const NAMED: &[&str] = &[$($name,)*];
    };
}
named_icons! {
    "add",
    "album",
    "bolt",
    "bookmark",
    "bug_report",
    "chat",
    "check",
    "close",
    "content_copy",
    "delete",
    "edit",
    "emoji_events",
    "explore",
    "extension",
    "favorite",
    "flag",
    "games-recent",
    "group",
    "history",
    "home",
    "info",
    "link",
    "lock",
    "lyrics",
    "map",
    "music_note",
    "notifications",
    "pause",
    "person",
    "play_arrow",
    "public",
    "push_pin",
    "refresh",
    "rocket_launch",
    "schedule",
    "search",
    "select_window",
    "settings",
    "shield",
    "shuffle",
    "skip_next",
    "skip_previous",
    "sports_esports",
    "star",
    "sticky_note_2",
    "storage",
    "swap_horiz",
    "sync",
    "timer",
    "visibility",
    "volume_off",
    "volume_up",
}

/// A plugin's icon: a built-in one by name, else none.
fn named_icon(name: &str) -> Option<Icon> {
    mace_proto::ICONS.iter().find(|n| **n == name).map(|n| Icon::Named(n))
}

/// The pixel sizes each icon comes in, in the order its file has them.
const ICON_SIZES: [u32; 6] = [16, 20, 24, 32, 40, 48];

impl Icon {
    fn coverage(self) -> &'static [u8] {
        match self {
            Icon::Refresh => include_bytes!("../icons/refresh.a8"),
            Icon::Link => include_bytes!("../icons/link.a8"),
            Icon::Servers => include_bytes!("../icons/storage.a8"),
            Icon::Games => include_bytes!("../icons/games-recent.a8"),
            Icon::Game => include_bytes!("../icons/sports_esports.a8"),
            Icon::Alts => include_bytes!("../icons/group.a8"),
            Icon::Settings => include_bytes!("../icons/settings.a8"),
            Icon::Close => include_bytes!("../icons/close.a8"),
            Icon::Focus => include_bytes!("../icons/select_window.a8"),
            Icon::Volume => include_bytes!("../icons/volume_up.a8"),
            Icon::Muted => include_bytes!("../icons/volume_off.a8"),
            Icon::Named(name) => named_coverage(name).unwrap_or(&[]),
            Icon::Picture(_) => &[],
        }
    }

    /// The icon `size` pixels wide, one byte of coverage a pixel.
    fn pixels(self, size: u32) -> &'static [u8] {
        let mut at = 0;
        for s in ICON_SIZES {
            let n = (s * s) as usize;
            if s == size {
                return &self.coverage()[at..at + n];
            }
            at += n;
        }
        &[]
    }
}

/// The icons made into textures so far, per context.
#[derive(Clone, Default)]
struct IconTextures(HashMap<(Icon, u32), egui::TextureHandle>);

/// Draw an icon in `color`, as big as `rect` is (in the size drawn for that
/// many pixels, on whole pixels, so it stays sharp).
fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    if let Icon::Picture(texture) = icon {
        painter.image(texture, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), color);
        return;
    }
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let wanted = rect.width().min(rect.height()) * ppp;
    let size = ICON_SIZES.iter().copied().find(|s| *s as f32 >= wanted - 0.5).unwrap_or(48);
    let key = egui::Id::unique("mace-icons");
    let made = ctx.data_mut(|d| d.get_temp_mut_or_default::<IconTextures>(key).0.get(&(icon, size)).map(|t| t.id()));
    let texture = match made {
        Some(id) => id,
        None => {
            let rgba: Vec<u8> = icon.pixels(size).iter().flat_map(|a| [255, 255, 255, *a]).collect();
            let image = egui::ColorImage::from_rgba_unmultiplied([size as usize; 2], &rgba);
            let handle = ctx.load_texture(format!("icon-{size}"), image, egui::TextureOptions::LINEAR);
            let id = handle.id();
            ctx.data_mut(|d| d.get_temp_mut_or_default::<IconTextures>(key).0.insert((icon, size), handle));
            id
        }
    };
    let side = size as f32 / ppp;
    let min = rect.center() - vec2(side, side) / 2.0;
    let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
    painter.image(texture, Rect::from_min_size(min, vec2(side, side)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                  color);
}

/// A smaller round icon button (24 points, a 16-point icon), for a card's slim strip.
fn small_icon_button(ui: &mut EUi, c: Colors, icon: Icon, text: &str, tint: Option<Color32>) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    if response.hovered() {
        ui.painter().circle_filled(rect.center(), 12.0, c.hover);
    }
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon, tint.unwrap_or(c.text));
    tip(response, text)
}

/// An icon button (32 points, a 20-point icon) for rows and headers: quiet until pointed at.
fn icon_button(ui: &mut EUi, c: Colors, icon: Icon, text: &str, tint: Option<Color32>) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(INNER_RADIUS), c.hover.lerp_to_gamma(c.text, 0.08));
    }
    let ink = tint.unwrap_or(if hovered { c.text } else { c.subtext });
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(20.0, 20.0)), icon, ink);
    tip(response, text)
}

/// An icon in the dock.
struct Item {
    key: &'static str,
    label: &'static str,
    icon: Icon,
    /// The page it opens (none: it acts at once).
    page: Option<Card>,
    /// Not there now: it takes no room.
    off: bool,
    /// Something in there is on.
    lit: bool,
}

/// A small text button (chips in the server list).
fn text_button(ui: &mut EUi, c: Colors, label: &str, selected: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(label.into(), regular(13.0), c.text);
    let size = galley.size() + vec2(28.0, 16.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if selected { c.accent } else if response.hovered() { c.hover.lerp_to_gamma(c.text, 0.08) } else { c.hover };
    let ink = if selected { c.on_accent } else { c.text };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, regular(13.0), ink);
    response
}

/// Which plugin menu a control is in, to say so when it's used.
struct PluginAt<'a> {
    plugin: &'a str,
    button: &'a str,
    /// When the menu came, for blocks that move on by themselves.
    arrived: Instant,
}

impl PluginAt<'_> {
    fn send(&self, actions: &mut Vec<Action>, key: &Option<String>, what: &str, value: Option<serde_json::Value>) {
        if let Some(key) = key {
            actions.push(Action::Send(ToMace::Plugin {
                plugin: self.plugin.into(), button: self.button.into(), key: key.clone(), what: what.into(), value,
            }));
        }
    }
}

fn small(ui: &mut EUi, c: Colors, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.5)).color(c.subtext)).truncate());
}

fn heading(ui: &mut EUi, c: Colors, text: &str) {
    ui.add_space(2.0);
    ui.label(egui::RichText::new(text).font(bold(12.0)).color(c.subtext));
}

/// Roblox gives places with a flag emoji in front; the panel's font has no flags.
fn plain_location(text: &str) -> String {
    let kept: String = text.chars().filter(|ch| !('\u{1F1E6}'..='\u{1F1FF}').contains(ch)).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn since(seconds: f64) -> String {
    let minutes = ((now() - seconds) / 60.0).max(0.0) as u64;
    match minutes {
        0 => "just joined".into(),
        1..=59 => format!("{minutes} min"),
        _ => format!("{} h {} min", minutes / 60, minutes % 60),
    }
}

/// "just now", "5 min ago", "3 h ago", "yesterday", "4 days ago".
fn ago(when: f64, now: f64) -> String {
    let minutes = ((now - when).max(0.0) / 60.0) as u64;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "yesterday".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

fn status(a: &Account, here: Option<&str>) -> String {
    if matches!(a.launch.as_deref(), Some("preparing" | "downloading" | "starting" | "updating")) {
        return "starting…".into();
    }
    if !a.running {
        return "not running".into();
    }
    let Some(server) = &a.server else { return "not in a game".into() };
    let mut text = if Some(server.job.as_str()) == here {
        "here".to_string()
    } else {
        format!("in {}", server.name.as_deref().unwrap_or("another game"))
    };
    if let Some(fps) = a.fps {
        text.push_str(&format!(" · {fps} FPS"));
    }
    text
}

/// A page. Pinned, it stays on screen while the panel is closed.
#[derive(Clone, PartialEq)]
enum Card {
    /// Who you're playing as, and where.
    Home,
    Servers,
    Alts,
    Games,
    Plugins,
    Plugin(String, String),
}

impl Card {
    fn id(&self) -> String {
        match self {
            Card::Home => "home".into(),
            Card::Servers => "servers".into(),
            Card::Alts => "alts".into(),
            Card::Games => "games".into(),
            Card::Plugins => "plugins".into(),
            Card::Plugin(plugin, button) => format!("plugin:{plugin}/{button}"),
        }
    }

    fn from_id(id: &str) -> Option<Card> {
        Some(match id {
            "home" => Card::Home,
            "servers" => Card::Servers,
            "alts" => Card::Alts,
            "games" => Card::Games,
            "plugins" => Card::Plugins,
            _ => {
                let (plugin, button) = id.strip_prefix("plugin:")?.split_once('/')?;
                Card::Plugin(plugin.into(), button.into())
            }
        })
    }

    fn width(&self) -> f32 {
        match self {
            Card::Servers => 480.0,
            Card::Plugin(..) => 440.0,
            _ => 360.0,
        }
    }
}

/// Where a card is drawn, and the room it has there.
#[derive(Clone, Copy)]
enum Place {
    /// Standing on the bottom of its room, as tall as it needs.
    Over(Rect),
    /// Hanging from the top of its room, as tall as it needs.
    Under(Rect),
    /// Filling its room.
    Fixed(Rect),
}

/// Where a page on the bar stands: the bar, and the middle of the page's icon.
struct Stand {
    bar: Rect,
    icon: f32,
}

/// A pinned card can't be made smaller than this.
const MIN_CARD: egui::Vec2 = egui::vec2(200.0, 44.0);

#[derive(Default)]
struct Browser {
    place: String,
    sort: Sort,
    list: Vec<PublicServer>,
    next: Option<String>,
    /// The cursor of the page being waited for (Some(None): the first page).
    waiting: Option<Option<String>>,
    /// When that page was asked for.
    asked: Option<Instant>,
    /// The next page couldn't be had: not asked for again before this.
    retry: Option<Instant>,
    error: String,
}

struct Toast {
    title: String,
    body: String,
    at: Instant,
}

/// Mace's own pages. They're about the server you're in, so they close when you leave it.
const OWN_PAGES: [&str; 5] = ["home", "servers", "games", "alts", "plugins"];

pub struct Ui {
    /// The server (its job) this account was in when last looked.
    job: Option<String>,
    /// Pinned pages closed in this game since they were about a server that was
    /// left: only here (the pins are every game's), until their icon brings them back.
    put_away: Vec<String>,
    /// The page on the bar.
    page: Option<Card>,
    /// The panel is closing: the page is gone at once, the bar slides out.
    pub folding: bool,
    /// Just opened, maybe with the page it had: what's on it is asked for again.
    reopened: bool,
    /// Where the bar was dragged to (its middle and top, as parts of the screen); none: its usual place.
    moved: Option<egui::Vec2>,
    /// The bar is being dragged, by this part of it.
    held: Option<egui::Vec2>,
    /// On its way back to its usual place: since when, and from where.
    returning: Option<(f64, egui::Pos2)>,
    /// When the moved bar's white bar was clicked: a second click sends it home, none folds it.
    handle_clicked: Option<f64>,
    /// How tall each page's contents were last.
    heights: HashMap<String, f32>,
    /// The colours the tooltips have.
    styled: Option<Colors>,
    #[cfg(test)]
    spots: HashMap<String, Rect>,
    next_id: u64,
    /// Mute states shown before Mace confirms them.
    muted: HashMap<String, (bool, Instant)>,
    avatars: HashMap<String, (Avatar, egui::TextureHandle)>,
    browser: Browser,
    toasts: Vec<Toast>,
    /// The plugin menus Mace was last told are showing (open, or pinned).
    told_open: Vec<(String, String)>,
    /// What's pinned, and where: Mace's (from the config), changed here first.
    pins: Vec<Pin>,
    /// The pins the config had when last looked at.
    seen_pins: Option<Vec<Pin>>,
    /// A pinned card is being dragged: the config's pins wait.
    dragging: bool,
    /// Where a progress bar was just seeked to, and when, by its place in its menu: shown until Mace's next menu.
    seeks: HashMap<String, (f64, Instant)>,
    /// The room each plugin menu was last said to have.
    sizes: HashMap<(String, String), (f32, f32)>,
    /// Where the bar, its page and pinned things were drawn this frame: clicks there are theirs, all others the game's.
    pub hits: Vec<Rect>,
    /// The screen, as of this frame.
    screen: Option<Rect>,
    /// Plugin pictures made into white masks, to draw as icons.
    masks: HashMap<String, (Avatar, egui::TextureHandle)>,
    /// What's typed in plugin menus' text fields: (the value Mace gave, the text now), by place in the menu.
    inputs: HashMap<String, (String, String)>,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui {
            job: Default::default(),
            put_away: OWN_PAGES.map(String::from).to_vec(),
            page: Default::default(),
            folding: Default::default(),
            reopened: Default::default(),
            moved: Default::default(),
            held: Default::default(),
            returning: Default::default(),
            handle_clicked: Default::default(),
            heights: Default::default(),
            styled: Default::default(),
            #[cfg(test)]
            spots: Default::default(),
            next_id: Default::default(),
            muted: Default::default(),
            avatars: Default::default(),
            browser: Default::default(),
            toasts: Default::default(),
            told_open: Default::default(),
            pins: Default::default(),
            seen_pins: Default::default(),
            dragging: Default::default(),
            seeks: Default::default(),
            sizes: Default::default(),
            hits: Default::default(),
            screen: Default::default(),
            masks: Default::default(),
            inputs: Default::default(),
        }
    }
}

impl Ui {
    pub fn opened(&mut self) {
        self.reopened = true;
        self.handle_clicked = None;
        self.held = None;
    }

    /// Toasts still on screen (or new ones to show).
    pub fn has_toasts(&self) -> bool {
        self.toasts.iter().any(|t| t.at.elapsed().as_secs_f32() < TOAST_SECONDS)
    }

    fn toast(&mut self, title: impl Into<String>, body: impl Into<String>) {
        self.toasts.push(Toast { title: title.into(), body: body.into(), at: Instant::now() });
        if self.toasts.len() > 8 {
            self.toasts.remove(0);
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.toast(text, "");
    }

    fn run(&mut self, actions: &mut Vec<Action>, args: &[&str]) {
        self.next_id += 1;
        actions.push(Action::Send(ToMace::Run { id: self.next_id, args: args.iter().map(|s| s.to_string()).collect() }));
    }

    fn texture(&mut self, ctx: &egui::Context, user: &str, avatars: &HashMap<String, Avatar>) -> Option<egui::TextureId> {
        let avatar = avatars.get(user)?;
        let fresh = self.avatars.get(user).is_none_or(|(a, _)| !Arc::ptr_eq(a, avatar));
        if fresh {
            let size = avatar.0 as usize;
            let image = egui::ColorImage::from_rgba_unmultiplied([size, size], &avatar.1);
            let handle = ctx.load_texture(format!("avatar-{user}"), image, egui::TextureOptions::LINEAR);
            self.avatars.insert(user.to_string(), (avatar.clone(), handle));
        }
        self.avatars.get(user).map(|(_, h)| h.id())
    }

    fn paint_avatar(&mut self, ui: &EUi, c: Colors, a: &Account, rect: Rect, avatars: &HashMap<String, Avatar>) {
        match a.user.as_deref().and_then(|u| self.texture(ui.ctx(), u, avatars)) {
            Some(id) => {
                egui::Image::new((id, rect.size())).corner_radius(CornerRadius::same((rect.width() / 2.0) as u8))
                    .paint_at(ui, rect);
            }
            None => {
                ui.painter().circle_filled(rect.center(), rect.width() / 2.0, c.hover.lerp_to_gamma(c.text, 0.08));
                let initial = a.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, initial, bold(rect.width() * 0.42), c.text);
            }
        }
    }

    fn is_muted(&self, a: &Account) -> Option<bool> {
        match self.muted.get(&a.id) {
            Some((m, at)) if at.elapsed().as_secs_f32() < 3.0 => Some(*m),
            _ => a.muted,
        }
    }

    fn toggle_mute(&mut self, actions: &mut Vec<Action>, a: &Account) {
        let now_muted = !self.is_muted(a).unwrap_or(false);
        self.muted.insert(a.id.clone(), (now_muted, Instant::now()));
        self.run(actions, &["mute", &a.id, if now_muted { "on" } else { "off" }]);
    }

    /// An icon was clicked: its page opens, or closes. One pinned somewhere is turned on and off there.
    fn open_page(&mut self, card: Card, actions: &mut Vec<Action>) {
        if self.is_pinned(&card.id()) {
            self.toggle_shown(&card.id(), actions);
        } else if self.page.as_ref() == Some(&card) {
            self.page = None;
        } else {
            self.heights.remove(&card.id());
            self.page = Some(card);
        }
    }

    /// A plugin's picture as a white mask, to be tinted like the built-in icons.
    fn mask(&mut self, ctx: &egui::Context, key: &str, avatars: &HashMap<String, Avatar>) -> Option<egui::TextureId> {
        let picture = avatars.get(key)?;
        let fresh = self.masks.get(key).is_none_or(|(a, _)| !Arc::ptr_eq(a, picture));
        if fresh {
            let size = picture.0 as usize;
            let rgba: Vec<u8> = picture.1.as_chunks::<4>().0.iter().flat_map(|p| [255, 255, 255, p[3]]).collect();
            let image = egui::ColorImage::from_rgba_unmultiplied([size, size], &rgba);
            let handle = ctx.load_texture(format!("mask-{key}"), image, egui::TextureOptions::LINEAR);
            self.masks.insert(key.to_string(), (picture.clone(), handle));
        }
        self.masks.get(key).map(|(_, h)| h.id())
    }

    /// The icon a plugin named: built in, or its picture (a puzzle piece until that arrives).
    fn plugin_icon(&mut self, ctx: &egui::Context, name: &str, avatars: &HashMap<String, Avatar>) -> Icon {
        if name.starts_with("plugin:") {
            if let Some(texture) = self.mask(ctx, name, avatars) {
                return Icon::Picture(texture);
            }
        } else if let Some(icon) = named_icon(name) {
            return icon;
        }
        Icon::Named("extension")
    }

    fn is_pinned(&self, id: &str) -> bool {
        self.pins.iter().any(|p| p.id == id)
    }

    /// Take the config's pins, unless one is being dragged.
    fn sync_pins(&mut self, d: &Snapshot) {
        let Some(config) = &d.config else { return };
        if self.seen_pins.as_ref() != Some(&config.pins) {
            self.seen_pins = Some(config.pins.clone());
            if !self.dragging {
                self.pins = config.pins.clone();
                self.moved = self.pins.iter().find(|p| p.id == BAR_PIN).map(|p| vec2(p.x, p.y));
            }
        }
    }

    /// Pin (at `at`) or unpin, and tell Mace, which keeps it for every game.
    fn set_pin(&mut self, id: &str, at: Option<egui::Pos2>, actions: &mut Vec<Action>) {
        self.pins.retain(|p| p.id != id);
        if let Some(at) = at {
            self.put_away.retain(|x| x != id);
            self.pins.push(Pin { id: id.into(), x: at.x, y: at.y, w: 0.0, h: 0.0, hidden: false });
        }
        actions.push(Action::Send(ToMace::Pins { pins: self.pins.clone() }));
    }

    /// Have Mace remember where the bar is (as a pin that's never shown).
    fn save_bar(&mut self, actions: &mut Vec<Action>) {
        self.pins.retain(|p| p.id != BAR_PIN);
        if let Some(at) = self.moved {
            self.pins.push(Pin { id: BAR_PIN.into(), x: at.x, y: at.y, w: 0.0, h: 0.0, hidden: true });
        }
        actions.push(Action::Send(ToMace::Pins { pins: self.pins.clone() }));
    }

    /// Whether a plugin's button is still there (its card goes with it).
    fn card_exists(card: &Card, d: &Snapshot) -> bool {
        match card {
            Card::Plugin(p, b) => d.plugins.iter().any(|x| x.plugin == *p && x.id == *b && !x.idle),
            _ => true,
        }
    }

    /// Tell Mace which plugin menus are showing (open or pinned), when that changes.
    fn tell_plugin_menu(&mut self, open: bool, d: &Snapshot, actions: &mut Vec<Action>) {
        // a plugin whose button went away closes its menu
        if self.page.as_ref().is_some_and(|card| !Self::card_exists(card, d)) {
            self.page = None;
        }
        let mut now: Vec<(String, String)> = self.pins.iter().filter(|p| !p.hidden).filter_map(|p| match Card::from_id(&p.id) {
            Some(Card::Plugin(plugin, button)) if Self::card_exists(&Card::Plugin(plugin.clone(), button.clone()), d) => {
                Some((plugin, button))
            }
            _ => None,
        }).collect();
        if open
            && let Some(Card::Plugin(plugin, button)) = self.page.clone()
            && !now.contains(&(plugin.clone(), button.clone()))
        {
            now.push((plugin, button));
        }
        // an open says the room it has, when that's known already
        let sizes = self.sizes.clone();
        let message = |(plugin, button): (String, String), what: &str| {
            let value = (what == "open").then(|| sizes.get(&(plugin.clone(), button.clone())))
                .flatten().map(|(w, h)| serde_json::json!({ "width": w, "height": h }));
            Action::Send(ToMace::Plugin { plugin, button, key: String::new(), what: what.into(), value })
        };
        for was in self.told_open.clone() {
            if !now.contains(&was) {
                actions.push(message(was, "close"));
            }
        }
        for shown in &now {
            if !self.told_open.contains(shown) {
                actions.push(message(shown.clone(), "open"));
            }
        }
        self.told_open = now;
    }

    /// Draw the panel; `progress` is how far the bar has come in, eased (0:
    /// closed, when only toasts and pins are drawn; it goes a little over 1 on the way in).
    pub fn show(&mut self, root: &mut EUi, progress: f32, d: &Snapshot) -> Vec<Action> {
        let mut actions = Vec::new();
        for (title, body) in &d.toasts {
            self.toast(title.clone(), body.clone());
        }
        for (_, ok, error) in &d.done {
            if !ok && !error.is_empty() {
                self.say(error.clone());
            }
        }
        for page in &d.pages {
            self.take_page(page);
        }
        for text in &d.copies {
            actions.push(Action::Copy(text.clone()));
        }
        if d.close {
            actions.push(Action::Close);
        }
        let theme = d.config.as_ref().map(|c| c.theme.clone()).unwrap_or_default();
        let c = Colors::of(&theme);
        let ctx = root.ctx().clone();
        let screen = ctx.content_rect();
        if self.styled != Some(c) {
            self.styled = Some(c);
            ctx.all_styles_mut(|style| {
                style.visuals.window_fill = c.surface;
                style.visuals.override_text_color = Some(c.text);
            });
        }

        self.hits.clear();
        self.screen = Some(root.ctx().content_rect());
        self.sync_pins(d);
        self.follow_server(d);
        // as at the start of the frame: one pinned in it shows from the next (or its pin would take the same click)
        let pinned_before = self.pins.clone();
        let open = progress > 0.0;
        if open {
            if std::mem::take(&mut self.reopened)
                && self.page == Some(Card::Servers)
                && let Some(server) = d.me().and_then(|me| me.server)
            {
                self.browse(&mut actions, &server.place);
            }
            let stand = self.dock(&ctx, c, d, screen, progress, &mut actions);
            if !self.folding && let Some(card) = self.page.clone().filter(|card| !self.is_pinned(&card.id())) {
                let w = card.width().min(screen.width() - 16.0);
                // over its icon, within the bar's ends; one wider than the bar over its middle
                let x = if w >= stand.bar.width() { stand.bar.center().x - w / 2.0 }
                        else { (stand.icon - w / 2.0).clamp(stand.bar.min.x, stand.bar.max.x - w) };
                let x = x.min(screen.max.x - w - 8.0).max(screen.min.x + 8.0).round();
                let place = if stand.bar.center().y < screen.center().y {
                    let y = stand.bar.max.y + PAGE_GAP;
                    let h = (screen.max.y - y - 12.0).clamp(160.0, PAGE_HEIGHT);
                    Place::Under(Rect::from_min_size(pos2(x, y), vec2(w, h)))
                } else {
                    let y = stand.bar.min.y - PAGE_GAP;
                    let h = (y - screen.min.y - 12.0).clamp(160.0, PAGE_HEIGHT);
                    Place::Over(Rect::from_min_size(pos2(x, y - h), vec2(w, h)))
                };
                self.card(&ctx, c, d, &card, place, &mut actions);
            }
        }
        // what's pinned stays where it was put (inside the screen), the panel open or not
        for pin in pinned_before {
            if !self.is_shown(&pin.id) {
                continue;
            }
            let Some(card) = Card::from_id(&pin.id).filter(|card| Self::card_exists(card, d)) else { continue };
            // its own size once resized, else as it comes
            let w = if pin.w > 0.0 { pin.w } else { card.width() }.clamp(MIN_CARD.x, (screen.width() - 16.0).max(MIN_CARD.x));
            let x = pin.x.clamp(screen.min.x + 8.0, (screen.max.x - w - 8.0).max(screen.min.x + 8.0));
            let y = pin.y.clamp(screen.min.y + 8.0, (screen.max.y - MIN_CARD.y - 8.0).max(screen.min.y + 8.0));
            let fixed = pin.h > 0.0;
            let h = if fixed { pin.h.clamp(MIN_CARD.y, (screen.max.y - y - 8.0).max(MIN_CARD.y)) }
                    else { (screen.max.y - y - 16.0).clamp(120.0, 600.0) };
            let room = Rect::from_min_size(pos2(x, y), vec2(w, h));
            self.card(&ctx, c, d, &card, if fixed { Place::Fixed(room) } else { Place::Under(room) }, &mut actions);
        }
        self.tell_plugin_menu(progress > 0.0, d, &mut actions);
        self.draw_toasts(&ctx, c, screen);
        actions
    }

    /// The dock's icons, in their order.
    fn items(&self, d: &Snapshot) -> Vec<Item> {
        let me = d.me();
        let away = me.as_ref().is_none_or(|me| me.server.is_none());
        let alts = d.state.as_ref().is_some_and(|s| {
            s.accounts.iter().any(|a| a.running && me.as_ref().is_some_and(|me| me.id != a.id))
        });
        let widgets = self.pins.iter().any(|p| !p.hidden && p.id.starts_with("plugin:"));
        let item = |key, label, icon, page, off, lit| Item { key, label, icon, page, off, lit };
        vec![
            item("home", "Home", Icon::Named("home"), Some(Card::Home), false, false),
            item("servers", "Servers", Icon::Servers, Some(Card::Servers), away, false),
            item("games", "Recent games", Icon::Games, Some(Card::Games), me.is_none(), false),
            item("alts", "Alts", Icon::Alts, Some(Card::Alts), me.is_none(), alts),
            item("plugins", "Plugins", Icon::Named("extension"), Some(Card::Plugins), d.plugins.is_empty(), widgets),
            item("rejoin", "Rejoin", Icon::Refresh, None, away, false),
            item("link", "Copy join link", Icon::Link, None, away, false),
            item("settings", "Mace Settings", Icon::Settings, None, false, false),
        ]
    }

    /// The bar's place when it's `width` wide.
    fn bar_rect(&self, screen: Rect, width: f32, now: f64) -> Rect {
        let usual = pos2(screen.center().x, screen.max.y - BAR_BOTTOM - BAR_HEIGHT);
        let mut at = match self.moved {
            Some(m) => pos2(screen.min.x + (m.x * screen.width()).clamp(width / 2.0, (screen.width() - width / 2.0).max(width / 2.0)),
                            screen.min.y + (m.y * screen.height()).clamp(0.0, (screen.height() - BAR_HEIGHT).max(0.0))),
            None => usual,
        };
        if let Some((start, from)) = self.returning {
            at = from + (at - from) * ease(((now - start) / 0.26) as f32);
        }
        Rect::from_min_size(pos2(at.x - width / 2.0, at.y), vec2(width, BAR_HEIGHT))
    }

    /// The bar. Says where a page on it stands.
    fn dock(&mut self, ctx: &egui::Context, c: Colors, d: &Snapshot, screen: Rect, progress: f32, actions: &mut Vec<Action>) -> Stand {
        let now = ctx.input(|i| i.time);
        if self.returning.is_some_and(|(start, _)| now - start > 0.26) {
            self.returning = None;
        }
        let items = self.items(d);
        let me = d.me();
        let id = egui::Id::unique("mace-dock");
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id));
        let on_bar = self.page.clone().filter(|p| !self.is_pinned(&p.id()));

        // every icon's room: as it ends up (only the open page's is wide), and as it is on the way there
        let mut ends = Vec::new();
        let mut widths = Vec::new();
        for item in &items {
            let wide = item.page.is_some() && item.page == on_bar;
            let to = if item.off {
                0.0
            } else if wide {
                (ITEM + painter.layout_no_wrap(item.label.into(), bold(14.0), c.text).size().x + 12.0).round()
            } else {
                ITEM
            };
            ends.push(to);
            widths.push(tween(ctx, id.with(("width", item.key)), to, SLIDE));
        }
        let total = |w: &[f32]| w.iter().sum::<f32>() + 2.0 * MARGIN;
        let end = self.bar_rect(screen, total(&ends), now);
        *BAR_AT.lock().unwrap() = Some(end.center());
        let mut stand = Stand { bar: end, icon: end.center().x };
        let mut x = end.min.x + MARGIN;
        for (item, w) in items.iter().zip(&ends) {
            if item.page.is_some() && item.page == on_bar {
                stand.icon = x + w / 2.0;
            }
            x += w;
        }

        // sliding in and out past the nearer of the top and the bottom
        let rest = self.bar_rect(screen, total(&widths), now);
        let upper = rest.center().y < screen.center().y;
        let away = if upper { screen.min.y - BAR_HEIGHT - 12.0 } else { screen.max.y + 12.0 };
        let bar = rest.translate(vec2(0.0, (away - rest.min.y) * (1.0 - progress)));

        egui::Area::new(id).order(egui::Order::Foreground).fade_in(false).constrain(false).fixed_pos(bar.min).show(ctx, |ui| {
            if !self.folding {
                self.hits.push(bar);
            }
            let painter = ui.painter().clone();
            painter.add(shadow().as_shape(bar, CornerRadius::same(RADIUS)));
            painter.rect_filled(bar, CornerRadius::same(RADIUS), c.background);
            // the whole bar can be dragged
            let held = ui.allocate_rect(bar, Sense::click_and_drag());
            let pointer = ctx.pointer_latest_pos().filter(|_| ui.rect_contains_pointer(bar));
            // the white bar, with some room round it
            let grip = Rect::from_min_max(pos2(bar.center().x - 36.0, bar.min.y), pos2(bar.center().x + 36.0, bar.min.y + 16.0));

            let mut clicked = None;
            let mut x = bar.min.x + MARGIN;
            for (item, w) in items.iter().zip(&widths) {
                let rect = Rect::from_min_size(pos2(x, bar.min.y), vec2(*w, BAR_HEIGHT));
                x += w;
                if *w < 1.0 {
                    continue;
                }
                #[cfg(test)]
                self.spots.insert(item.key.into(), rect);
                let response = ui.interact(rect, id.with(item.key), Sense::click());
                let on = item.page.as_ref().is_some_and(|p| self.page.as_ref() == Some(p) || self.is_shown(&p.id()));
                let bright = on || response.hovered();
                let inside = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
                let middle = pos2(rect.min.x + ITEM / 2.0, rect.center().y);
                match me.as_ref().filter(|_| item.key == "home") {
                    Some(me) => {
                        // your picture, for the page about you
                        let picture = Rect::from_center_size(middle, vec2(28.0, 28.0));
                        let ink = if bright { 1.0 } else { 0.8 };
                        match me.user.as_deref().and_then(|u| self.texture(ctx, u, &d.avatars)) {
                            Some(texture) => {
                                let clip = ui.clip_rect();
                                ui.set_clip_rect(rect.intersect(clip));
                                egui::Image::new((texture, picture.size())).corner_radius(CornerRadius::same(INNER_RADIUS))
                                    .tint(Color32::WHITE.gamma_multiply(ink)).paint_at(ui, picture);
                                ui.set_clip_rect(clip);
                            }
                            None => {
                                inside.rect_filled(picture, CornerRadius::same(INNER_RADIUS), c.hover);
                                let initial = me.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                                inside.text(middle, Align2::CENTER_CENTER, initial, bold(13.0), c.text.gamma_multiply(ink));
                            }
                        }
                    }
                    None => paint_icon(&inside, Rect::from_center_size(middle, vec2(22.0, 22.0)), item.icon,
                                       if bright { c.text } else { c.subtext }),
                }
                let named = ((w - ITEM) / 24.0).clamp(0.0, 1.0);
                if named > 0.0 {
                    inside.text(pos2(middle.x + 20.0, middle.y), Align2::LEFT_CENTER, item.label, bold(14.0), c.text.gamma_multiply(named));
                }
                if item.lit && !on {
                    painter.circle_filled(pos2(middle.x, bar.max.y - 9.0), 2.0, c.text);
                }
                let on_grip = pointer.is_some_and(|p| grip.contains(p));
                if response.clicked() && !on_grip {
                    clicked = Some((item.key, item.page.clone()));
                }
                if self.held.is_none() {
                    tip(response, if on_grip { "Fold away" } else { item.label });
                }
            }

            // the white bar: it bends the way the bar would go
            let over_grip = pointer.is_some_and(|p| grip.contains(p));
            let (width, bend, ink) = if self.held.is_some() {
                (64.0, 0.0, 1.0)
            } else if over_grip {
                (34.0, if upper { -5.0 } else { 5.0 }, 1.0)
            } else if pointer.is_some() {
                (48.0, 0.0, 0.7)
            } else {
                (36.0, 0.0, 0.38)
            };
            let shape = |name: &str, to: f32| tween(ctx, id.with(name), to, 0.2);
            handle(&painter, pos2(bar.center().x, bar.min.y + 7.0), shape("grip-width", width), shape("grip-bend", bend),
                   c.background.lerp_to_gamma(Color32::WHITE, shape("grip-ink", ink)));

            self.drag_dock(ctx, screen, rest, &held, actions);
            let released = ctx.input(|i| i.pointer.primary_clicked());
            if released && over_grip && self.held.is_none() {
                self.click_handle(now, rest, actions);
            }
            if let Some((key, page)) = clicked {
                self.click_item(key, page, me.as_ref(), actions);
            }
        });
        // one click on the white bar of a moved bar folds it, once it's clear there's no second
        if self.handle_clicked.is_some_and(|at| now - at > DOUBLE_CLICK) {
            self.handle_clicked = None;
            actions.push(Action::Close);
        }
        stand
    }

    fn drag_dock(&mut self, ctx: &egui::Context, screen: Rect, rest: Rect, held: &Response, actions: &mut Vec<Action>) {
        if held.drag_started()
            && let Some(from) = ctx.input(|i| i.pointer.press_origin())
        {
            self.held = Some(from - pos2(rest.center().x, rest.min.y));
            self.returning = None;
            self.handle_clicked = None;
            self.dragging = true;
        }
        let Some(grab) = self.held else { return };
        if let Some(pointer) = ctx.pointer_latest_pos().filter(|_| held.dragged()) {
            let to = pointer - grab;
            let usual = pos2(screen.center().x, screen.max.y - BAR_BOTTOM - BAR_HEIGHT);
            self.moved = ((to - usual).length() > SNAP)
                .then(|| vec2((to.x - screen.min.x) / screen.width(), (to.y - screen.min.y) / screen.height()));
        }
        if !held.dragged() {
            self.held = None;
            self.dragging = false;
            self.save_bar(actions);
        }
    }

    fn click_handle(&mut self, now: f64, rest: Rect, actions: &mut Vec<Action>) {
        if self.moved.is_none() {
            actions.push(Action::Close);
        } else if self.handle_clicked.take().is_some() {
            self.returning = Some((now, pos2(rest.center().x, rest.min.y)));
            self.moved = None;
            self.save_bar(actions);
        } else {
            self.handle_clicked = Some(now);
        }
    }

    fn click_item(&mut self, key: &str, page: Option<Card>, me: Option<&Account>, actions: &mut Vec<Action>) {
        let server = me.and_then(|me| me.server.as_ref());
        match (key, page) {
            (_, Some(Card::Servers)) => {
                self.open_page(Card::Servers, actions);
                if let Some(server) = server.filter(|_| self.page == Some(Card::Servers) || self.is_shown("servers")) {
                    self.browse(actions, &server.place);
                }
            }
            (_, Some(page)) => self.open_page(page, actions),
            ("link", _) => {
                if let Some(server) = server {
                    actions.push(Action::Copy(server.link.clone()));
                    self.say("Link copied");
                }
            }
            ("rejoin", _) => {
                if let Some(me) = me {
                    self.run(actions, &["rejoin", &me.id]);
                    self.say("Rejoining…");
                }
            }
            _ => {
                self.run(actions, &["settings"]);
                self.say("Opening Mace Settings…");
            }
        }
    }

    /// A page's title and the line under it.
    fn head(card: &Card, d: &Snapshot) -> (String, String) {
        match card {
            Card::Home => match d.me() {
                Some(me) => (me.name.clone(), if me.username.is_empty() { String::new() } else { format!("@{}", me.username) }),
                None => ("Mace".into(), if d.connected { "Loading…" } else { "Connecting to Mace…" }.into()),
            },
            Card::Servers => ("Servers".into(), d.me().and_then(|me| me.server).and_then(|s| s.name).unwrap_or_default()),
            Card::Alts => ("Alts".into(), String::new()),
            Card::Games => ("Recent games".into(), String::new()),
            Card::Plugins => ("Plugins".into(), String::new()),
            Card::Plugin(plugin, button) => match d.menus.get(&(plugin.clone(), button.clone())) {
                Some((menu, _)) => (menu.title.clone(), menu.subtitle.clone().unwrap_or_default()),
                None => (d.plugins.iter().find(|p| p.plugin == *plugin && p.id == *button).map_or(String::new(), |p| p.tip.clone()),
                         "Loading…".into()),
            },
        }
    }

    /// A page: on the bar, or pinned where it was put (then moved by its top,
    /// and resized by its corner). Dragged by its top it comes off the bar and
    /// stays where it's let go. Its pin is at its top right. A plugin menu with
    /// no title gets a slim strip on top (a grip and the pin) instead of a header.
    fn card(&mut self, ctx: &egui::Context, c: Colors, d: &Snapshot, card: &Card, place: Place, actions: &mut Vec<Action>) {
        let id = card.id();
        let pinned = self.is_pinned(&id);
        let strip = match card {
            Card::Plugin(p, b) => d.menus.get(&(p.clone(), b.clone())).is_some_and(|(menu, _)| menu.title.is_empty()),
            _ => false,
        };
        let (title_text, subtitle) = Self::head(card, d);
        // a slim card has thin margins and no header at all: its grip and pin show over it when pointed at
        let head = if strip { 0.0 } else if subtitle.is_empty() { 56.0 } else { 64.0 };
        let (margin, top, bottom) = if strip { (10.0, 10.0, 8.0) } else { (12.0, head + 12.0, 12.0) };
        let (Place::Over(room) | Place::Under(room) | Place::Fixed(room)) = place;
        let fixed = matches!(place, Place::Fixed(_));
        let key = egui::Id::unique(("mace-card", &id));
        // on the bar it grows from there: as tall as its contents were a frame ago, easing to a new height
        let known = self.heights.get(&id).copied();
        let tall = match (pinned, known) {
            (true, _) => None,
            (_, Some(h)) => Some(tween(ctx, key.with("height"), h, SLIDE).round()),
            _ => {
                ctx.data_mut(|data| data.remove::<(f32, f32, f64)>(key.with("height")));
                None
            }
        };
        let corner = match (place, tall) {
            (Place::Over(room), Some(h)) => pos2(room.min.x, room.max.y - h),
            _ => room.min,
        };
        let radius = CornerRadius::same(if strip { 16 } else { RADIUS });
        let shown = egui::Area::new(key).order(egui::Order::Foreground).fade_in(false).constrain(false)
            .fixed_pos(corner)
            .show(ctx, |ui| {
                if known.is_none() && !pinned {
                    // its height isn't known before it's laid out once
                    ui.set_opacity(0.0);
                }
                let back = ui.painter().add(egui::Shape::Noop);
                let inner = egui::Margin { left: margin as i8, right: margin as i8, top: top as i8, bottom: bottom as i8 };
                let frame = egui::Frame::new().inner_margin(inner)
                    .show(ui, |ui| {
                        let (width, height) = (room.width() - 2.0 * margin, room.height() - top - bottom);
                        ui.set_width(width);
                        ui.set_max_height(height);
                        if fixed {
                            ui.set_min_height(height);
                        }
                        if let Some(h) = tall {
                            let clip = Rect::from_min_size(corner, vec2(room.width(), h - bottom / 2.0));
                            ui.set_clip_rect(clip.intersect(ui.clip_rect()));
                        }
                        match card {
                            Card::Home => self.home(ui, c, d),
                            Card::Servers => self.servers(ui, c, d, actions),
                            Card::Alts => self.alts(ui, c, d, actions),
                            Card::Games => self.games(ui, c, d, actions),
                            Card::Plugins => self.plugins_list(ui, c, d, actions),
                            Card::Plugin(plugin, button) => {
                                // plugins hear the room their menu has (0 high: as tall as it needs)
                                self.tell_size(plugin, button, width, if fixed { height } else { 0.0 }, actions);
                                self.plugin_menu(ui, c, d, plugin, button, actions);
                            }
                        }
                    });
                let natural = frame.response.rect;
                self.heights.insert(id.clone(), natural.height().round());
                let rect = Rect::from_min_size(natural.min, vec2(natural.width(), tall.unwrap_or(natural.height())));
                #[cfg(test)]
                self.spots.insert(format!("page:{id}"), rect);
                let mut shapes: Vec<egui::Shape> = vec![shadow().as_shape(rect, radius).into(),
                                                        egui::epaint::RectShape::filled(rect, radius, c.background).into()];
                let top_part = Rect::from_min_size(rect.min, vec2(rect.width(), head));
                if !strip {
                    let round = CornerRadius { nw: RADIUS, ne: RADIUS, sw: 0, se: 0 };
                    shapes.push(egui::epaint::RectShape::filled(top_part, round, c.head).into());
                }
                ui.painter().set(back, egui::Shape::Vec(shapes));
                if !strip {
                    let buttons = if *card == Card::Servers { 2.0 } else { 1.0 };
                    let width = rect.width() - 18.0 - 14.0 - 34.0 * buttons;
                    let name = line(ui.painter(), &title_text, bold(17.0), c.text, width);
                    let mid = if subtitle.is_empty() { head / 2.0 + 2.0 } else { 26.0 };
                    ui.painter().galley(pos2(rect.min.x + 18.0, rect.min.y + mid - name.size().y / 2.0), name, c.text);
                    if !subtitle.is_empty() {
                        let below = line(ui.painter(), &subtitle, regular(13.0), c.subtext, width);
                        ui.painter().galley(pos2(rect.min.x + 18.0, rect.min.y + 46.0 - below.size().y / 2.0), below, c.subtext);
                    }
                    let grab = Rect::from_min_size(rect.min, vec2(rect.width() - 14.0 - 34.0 * buttons, head));
                    let drag = ui.interact(grab, ui.scope_id().with("drag"), Sense::click_and_drag());
                    let over = drag.hovered();
                    let shape = |name: &str, to: f32| tween(ctx, key.with(name), to, 0.2);
                    let (w, ink) = if drag.dragged() { (64.0, 1.0) } else if over { (52.0, 0.88) } else { (36.0, 0.38) };
                    handle(ui.painter(), pos2(rect.center().x, rect.min.y + 8.0), shape("grip-width", w), 0.0,
                           c.head.lerp_to_gamma(Color32::WHITE, shape("grip-ink", ink)));
                    if !pinned && drag.drag_started() {
                        // it comes off the bar, under the pointer
                        self.set_pin(&id, Some(rect.min), actions);
                        self.page = None;
                    }
                    self.move_pin(&id, &drag, actions);
                }
                // a slim card's grip and pin, while it's pointed at (or being moved)
                let near = ui.rect_contains_pointer(rect) || self.dragging;
                // clicks here are the card's
                self.hits.push(rect);
                if pinned {
                    // a slim one is moved by its grip
                    if strip {
                        let handle = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 8.0), vec2(80.0, 16.0));
                        let drag = ui.interact(handle, ui.scope_id().with("drag"), Sense::drag());
                        self.move_pin(&id, &drag, actions);
                    }
                    // resized by its corner
                    let corner = Rect::from_min_size(rect.max - vec2(18.0, 18.0), vec2(18.0, 18.0));
                    let resize = ui.interact(corner, ui.scope_id().with("resize"), Sense::drag());
                    let ink = if resize.hovered() || resize.dragged() { c.text } else { c.subtext.gamma_multiply(0.6) };
                    for step in [5.0, 9.0] {
                        ui.painter().line_segment([pos2(rect.max.x - 5.0, rect.max.y - step), pos2(rect.max.x - step, rect.max.y - 5.0)],
                                                  egui::Stroke::new(1.5, ink));
                    }
                    if resize.dragged() {
                        self.dragging = true;
                        let delta = resize.drag_delta();
                        if let Some(pin) = self.pins.iter_mut().find(|p| p.id == id) {
                            let (w, h) = (if pin.w > 0.0 { pin.w } else { rect.width() }, if pin.h > 0.0 { pin.h } else { rect.height() });
                            pin.w = (w + delta.x).max(MIN_CARD.x);
                            pin.h = (h + delta.y).max(MIN_CARD.y);
                        }
                    }
                    if resize.drag_stopped() {
                        self.dragging = false;
                        actions.push(Action::Send(ToMace::Pins { pins: self.pins.clone() }));
                    }
                }
                if strip && near {
                    // a grip: what to hold to move it
                    let grip = pos2(rect.center().x, rect.min.y + 7.0);
                    ui.painter().rect_filled(Rect::from_center_size(grip, vec2(26.0, 12.0)), CornerRadius::same(6),
                                             Color32::from_black_alpha(120));
                    for (dx, dy) in [(-5.0, -2.0), (0.0, -2.0), (5.0, -2.0), (-5.0, 2.0), (0.0, 2.0), (5.0, 2.0)] {
                        ui.painter().circle_filled(grip + vec2(dx, dy), 1.2, c.subtext.gamma_multiply(0.8));
                    }
                }
                if *card == Card::Servers {
                    let at = Rect::from_min_size(pos2(rect.max.x - 10.0 - 66.0, rect.min.y + head / 2.0 - 16.0), vec2(32.0, 32.0));
                    if icon_button(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), c, Icon::Refresh, "Refresh", None).clicked() {
                        self.ask_page(actions, None);
                    }
                }
                if strip && !near {
                    return rect;
                }
                // slim: at the top left, over the corner (where Spotify's mini-player has its close)
                let at = if strip {
                    Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(24.0, 24.0))
                } else {
                    Rect::from_min_size(pos2(rect.max.x - 10.0 - 32.0, rect.min.y + head / 2.0 - 16.0), vec2(32.0, 32.0))
                };
                if strip {
                    ui.painter().circle_filled(at.center(), 12.0, Color32::from_black_alpha(150));
                }
                let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(at));
                // pinned: it closes (kept where it is; the bar brings it back); on the bar: it's pinned
                let (icon, tip) = if pinned { (Icon::Close, "Close") } else { (Icon::Named("push_pin"), "Keep on screen") };
                let tint = strip.then_some(if pinned { c.text } else { c.subtext });
                let clicked = if strip {
                    small_icon_button(&mut corner, c, icon, tip, tint).clicked()
                } else {
                    icon_button(&mut corner, c, icon, tip, tint).clicked()
                };
                if clicked {
                    if pinned {
                        self.toggle_shown(&id, actions);
                    } else {
                        // it stays where it is, off the bar
                        self.set_pin(&id, Some(rect.min), actions);
                        self.page = None;
                    }
                }
                rect
            });
        // what the plugin's menu has pop out under it, in a card of its own as tall as it needs
        let Card::Plugin(plugin, button) = card else { return };
        let Some((menu, arrived)) = d.menus.get(&(plugin.clone(), button.clone())).cloned() else { return };
        if menu.below.is_empty() {
            return;
        }
        let rect = shown.inner;
        let below = egui::Area::new(egui::Id::unique(("mace-card-below", &id))).order(egui::Order::Foreground).fade_in(false)
            .constrain(false).fixed_pos(pos2(rect.min.x, rect.max.y + 6.0))
            .show(ctx, |ui| {
                egui::Frame::new().fill(c.background).corner_radius(CornerRadius::same(16)).inner_margin(12.0).shadow(shadow())
                    .show(ui, |ui| {
                        ui.set_width(rect.width() - 24.0);
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        let at = PluginAt { plugin, button, arrived };
                        for (i, node) in menu.below.iter().enumerate() {
                            self.block(ui, c, d, node, &at, &format!("b{i}"), actions);
                        }
                    }).response.rect
            });
        self.hits.push(below.inner);
    }

    /// A pinned page follows its handle.
    fn move_pin(&mut self, id: &str, drag: &Response, actions: &mut Vec<Action>) {
        if drag.dragged() {
            self.dragging = true;
            let delta = drag.drag_delta();
            if let Some(pin) = self.pins.iter_mut().find(|p| p.id == id) {
                pin.x += delta.x;
                pin.y += delta.y;
            }
        }
        if drag.drag_stopped() {
            self.dragging = false;
            actions.push(Action::Send(ToMace::Pins { pins: self.pins.clone() }));
        }
    }

    /// Whether a pinned card is on screen (not turned off from the bar, nor put away here).
    fn is_shown(&self, id: &str) -> bool {
        self.pins.iter().any(|p| p.id == id && !p.hidden) && !self.put_away.iter().any(|x| x == id)
    }

    /// Whether anything pinned is on screen.
    pub fn shows_pins(&self) -> bool {
        self.pins.iter().any(|p| self.is_shown(&p.id))
    }

    /// Leaving a server, or going to another, closes Mace's pages (plugins' widgets stay).
    fn follow_server(&mut self, d: &Snapshot) {
        let Some(me) = d.me() else { return };
        let job = me.server.map(|s| s.job);
        if self.job.is_some() && self.job != job {
            self.put_away = OWN_PAGES.map(String::from).to_vec();
            if !matches!(self.page, Some(Card::Plugin(..))) {
                self.page = None;
            }
        }
        self.job = job;
    }

    /// Turn a widget (a pinned card) off or on from the bar, kept where it
    /// was; one never pinned shows at the top right.
    fn toggle_shown(&mut self, id: &str, actions: &mut Vec<Action>) {
        let show = !self.is_shown(id);
        self.put_away.retain(|x| x != id);
        match self.pins.iter_mut().find(|p| p.id == id) {
            Some(pin) => pin.hidden = !show,
            None => {
                let screen = self.screen.unwrap_or(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0)));
                let w = Card::from_id(id).map_or(440.0, |c| c.width());
                let at = pos2(screen.max.x - w - 24.0, screen.min.y + 24.0);
                self.pins.push(Pin { id: id.into(), x: at.x, y: at.y, w: 0.0, h: 0.0, hidden: false });
            }
        }
        actions.push(Action::Send(ToMace::Pins { pins: self.pins.clone() }));
    }

    /// The plugins' list: each plugin's widget, and whether it's on screen.
    fn plugins_list(&mut self, ui: &mut EUi, c: Colors, d: &Snapshot, actions: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for p in d.plugins.clone() {
            let id = Card::Plugin(p.plugin.clone(), p.id.clone()).id();
            let on = self.is_shown(&id);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
            row_back(ui, c, rect, response.hovered());
            let icon = self.plugin_icon(ui.ctx(), &p.icon, &d.avatars);
            let picture = Rect::from_center_size(pos2(rect.min.x + 12.0 + 16.0, rect.center().y), vec2(32.0, 32.0));
            ui.painter().circle_filled(picture.center(), 16.0, c.hover.lerp_to_gamma(c.text, 0.08));
            paint_icon(ui.painter(), picture.shrink(7.0), icon, c.text);
            let line = if p.idle { "Nothing to show now" } else { "" };
            let x = picture.max.x + 12.0;
            two_lines_at(ui.painter(), c, x, rect.center().y, rect.max.x - 64.0 - x, &p.tip, line, 14.0);
            let switch = Rect::from_center_size(pos2(rect.max.x - 12.0 - 18.0, rect.center().y), vec2(36.0, 20.0));
            ui.painter().rect_filled(switch, CornerRadius::same(10), if on { c.accent } else { c.hover.lerp_to_gamma(c.text, 0.18) });
            let knob = if on { switch.max.x - 10.0 } else { switch.min.x + 10.0 };
            ui.painter().circle_filled(pos2(knob, switch.center().y), 7.0, if on { c.on_accent } else { c.text });
            if response.clicked() {
                self.toggle_shown(&id, actions);
            }
        }
    }

    /// Tell a plugin the room its menu has, when that changed.
    fn tell_size(&mut self, plugin: &str, button: &str, width: f32, height: f32, actions: &mut Vec<Action>) {
        let key = (plugin.to_string(), button.to_string());
        let size = (width.round(), height.round());
        if self.sizes.get(&key) == Some(&size) {
            return;
        }
        self.sizes.insert(key, size);
        actions.push(Action::Send(ToMace::Plugin {
            plugin: plugin.into(), button: button.into(), key: String::new(), what: "size".into(),
            value: Some(serde_json::json!({ "width": size.0, "height": size.1 })),
        }));
    }

    fn alts(&mut self, ui: &mut EUi, c: Colors, d: &Snapshot, actions: &mut Vec<Action>) {
        let (Some(state), Some(config), Some(me)) = (&d.state, &d.config, d.me()) else { return };
        let here = me.server.as_ref().map(|s| s.job.clone());
        let others: Vec<&Account> = state.accounts.iter().filter(|a| a.id != me.id).collect();
        let running: Vec<&Account> = others.iter().copied().filter(|a| a.running).collect();
        let addable: Vec<&Account> = others.iter().copied()
            .filter(|a| !a.running || (here.is_some() && a.server.as_ref().map(|s| &s.job) != here.as_ref()))
            .collect();
        if others.is_empty() {
            small(ui, c, "No other accounts");
            return;
        }
        let height = (ui.max_rect().bottom() - ui.cursor().top()).max(120.0);
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if !running.is_empty() {
                heading(ui, c, "Running");
                for alt in &running {
                    self.alt_row(ui, c, alt, here.as_deref(), config.can_focus, &d.avatars, actions);
                }
            }
            if !addable.is_empty() {
                ui.add_space(4.0);
                heading(ui, c, if here.is_some() { "Add to this server" } else { "Start" });
                if here.is_some() && addable.len() > 1
                    && self.pick_row(ui, c, None, "Everyone", "", &d.avatars).clicked()
                {
                    self.run(actions, &["gather", &me.id]);
                    self.say("Bringing everyone…");
                    self.page = None;
                }
                for alt in &addable {
                    let line = status(alt, here.as_deref());
                    if self.pick_row(ui, c, Some(alt), &alt.name, &line, &d.avatars).clicked() {
                        if here.is_some() {
                            self.run(actions, &["start", &alt.id, &me.id]);
                            self.say(format!("{} is joining…", alt.name));
                        } else {
                            self.run(actions, &["start", &alt.id]);
                            self.say(format!("Starting {}…", alt.name));
                        }
                        self.page = None;
                    }
                }
            }
        });
    }

    /// You, and the server you're in.
    fn home(&mut self, ui: &mut EUi, c: Colors, d: &Snapshot) {
        let Some(me) = d.me() else {
            small(ui, c, if d.connected { "Loading…" } else { "Connecting to Mace…" });
            return;
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        row_back(ui, c, rect, false);
        let Some(server) = &me.server else {
            two_lines_at(ui.painter(), c, rect.min.x + 14.0, rect.center().y, rect.width() - 28.0,
                         if me.running { "Not in a game" } else { "Starting…" }, "", 14.0);
            return;
        };
        let icon = Rect::from_center_size(pos2(rect.min.x + 12.0 + 18.0, rect.center().y), vec2(36.0, 36.0));
        match server.universe.as_ref().and_then(|u| self.texture(ui.ctx(), &format!("game:{u}"), &d.avatars)) {
            Some(id) => egui::Image::new((id, icon.size())).corner_radius(CornerRadius::same(8)).paint_at(ui, icon),
            None => {
                ui.painter().rect_filled(icon, CornerRadius::same(8), c.hover.lerp_to_gamma(c.text, 0.08));
                paint_icon(ui.painter(), icon.shrink(8.0), Icon::Game, c.subtext);
            }
        }
        let facts = [server.location.as_deref().map(plain_location), server.since.map(since),
                     server.ping.map(|ping| format!("{ping} ms"))]
            .into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let x = icon.max.x + 12.0;
        two_lines_at(ui.painter(), c, x, rect.center().y, rect.max.x - 12.0 - x, server.name.as_deref().unwrap_or("This game"), &facts, 14.0);
    }

    fn games(&mut self, ui: &mut EUi, c: Colors, d: &Snapshot, actions: &mut Vec<Action>) {
        let (Some(state), Some(me)) = (&d.state, d.me()) else { return };
        if state.games.is_empty() {
            small(ui, c, "Games you play show up here");
            return;
        }
        let height = (ui.max_rect().bottom() - ui.cursor().top()).max(120.0);
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for game in &state.games {
                let who = state.accounts.iter().find(|a| a.id == game.account).map_or("", |a| a.name.as_str());
                let line = [who.to_string(), ago(game.when, state.now)].into_iter().filter(|s| !s.is_empty())
                    .collect::<Vec<_>>().join(" · ");
                if self.game_row(ui, c, game, &line, &d.avatars).clicked() {
                    let link = format!("roblox://experiences/start?placeId={}", game.place);
                    self.run(actions, &["start", &me.id, &link]);
                    self.say(format!("Joining {}…", game.name));
                    self.page = None;
                }
            }
        });
    }

    fn game_row(&mut self, ui: &mut EUi, c: Colors, game: &Game, line: &str, avatars: &HashMap<String, Avatar>) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
        row_back(ui, c, rect, response.hovered());
        let icon = Rect::from_center_size(pos2(rect.min.x + 12.0 + 18.0, rect.center().y), vec2(36.0, 36.0));
        match self.texture(ui.ctx(), &format!("game:{}", game.universe), avatars) {
            Some(id) => egui::Image::new((id, icon.size())).corner_radius(CornerRadius::same(8)).paint_at(ui, icon),
            None => {
                ui.painter().rect_filled(icon, CornerRadius::same(8), c.hover.lerp_to_gamma(c.text, 0.08));
                paint_icon(ui.painter(), icon.shrink(8.0), Icon::Game, c.subtext);
            }
        }
        let x = icon.max.x + 12.0;
        two_lines_at(ui.painter(), c, x, rect.center().y, rect.max.x - 12.0 - x, &game.name, line, 14.0);
        tip(response, &format!("Play {}", game.name))
    }

    #[allow(clippy::too_many_arguments)]
    fn alt_row(&mut self, ui: &mut EUi, c: Colors, a: &Account, here: Option<&str>, can_focus: bool,
               avatars: &HashMap<String, Avatar>, actions: &mut Vec<Action>) {
        // the avatar and text are drawn; only the buttons are widgets
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        row_back(ui, c, rect, false);
        let avatar = Rect::from_center_size(pos2(rect.min.x + 12.0 + 18.0, rect.center().y), vec2(36.0, 36.0));
        self.paint_avatar(ui, c, a, avatar, avatars);
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 12.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)));
        let x = avatar.max.x + 12.0;
        let buttons = if can_focus { 3.0 } else { 2.0 } * 36.0;
        two_lines_at(ui.painter(), c, x, rect.center().y, rect.max.x - 8.0 - buttons - 12.0 - x, &a.name,
                     &status(a, here), 14.0);
        row.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_button(ui, c, Icon::Close, &format!("Stop {}", a.name), Some(c.danger)).clicked() {
                self.run(actions, &["stop", &a.id]);
                self.say(format!("Stopping {}…", a.name));
            }
            if can_focus && icon_button(ui, c, Icon::Focus, &format!("Switch to {}", a.name), None).clicked() {
                self.run(actions, &["focus", &a.id]);
            }
            if let Some(muted) = self.is_muted(a) {
                let icon = if muted { Icon::Muted } else { Icon::Volume };
                if icon_button(ui, c, icon, if muted { "Unmute" } else { "Mute" }, None).clicked() {
                    self.toggle_mute(actions, a);
                }
            }
        });
    }

    fn pick_row(&mut self, ui: &mut EUi, c: Colors, a: Option<&Account>, name: &str, line: &str,
                avatars: &HashMap<String, Avatar>) -> Response {
        // one target, the whole row: everything in it is drawn, so no part of it takes the pointer
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
        row_back(ui, c, rect, response.hovered());
        let avatar = Rect::from_center_size(pos2(rect.min.x + 12.0 + 18.0, rect.center().y), vec2(36.0, 36.0));
        match a {
            Some(a) => self.paint_avatar(ui, c, a, avatar, avatars),
            None => {
                ui.painter().circle_filled(avatar.center(), 18.0, c.hover.lerp_to_gamma(c.text, 0.08));
                paint_icon(ui.painter(), avatar.shrink(8.0), Icon::Alts, c.text);
            }
        }
        let x = avatar.max.x + 12.0;
        two_lines_at(ui.painter(), c, x, rect.center().y, rect.max.x - 12.0 - x, name, line, 14.0);
        response
    }

    // -- the server browser

    /// Load this game's servers.
    fn browse(&mut self, actions: &mut Vec<Action>, place: &str) {
        if self.browser.place != place {
            self.browser = Browser { place: place.into(), ..Default::default() };
        }
        self.ask_page(actions, None);
    }

    fn ask_page(&mut self, actions: &mut Vec<Action>, cursor: Option<String>) {
        if cursor.is_none() {
            self.browser.error.clear();
        }
        self.browser.waiting = Some(cursor.clone());
        self.browser.asked = Some(Instant::now());
        self.browser.retry = None;
        actions.push(Action::Send(ToMace::Servers { place: self.browser.place.clone(), sort: self.browser.sort, cursor }));
    }

    fn take_page(&mut self, page: &ServerPage) {
        let b = &mut self.browser;
        if page.place != b.place || page.sort != b.sort || b.waiting.as_ref() != Some(&page.cursor) {
            return;
        }
        b.waiting = None;
        b.error = page.error.clone();
        if page.cursor.is_some() && !page.error.is_empty() {
            // the list goes on after this page: keep its place and ask again in a while
            b.next = page.cursor.clone();
            b.retry = Some(Instant::now() + PAGE_RETRY);
            return;
        }
        if page.cursor.is_none() {
            b.list.clear();
        }
        for s in &page.list {
            if !b.list.iter().any(|x| x.id == s.id) {
                b.list.push(s.clone());
            }
        }
        b.next = page.next.clone();
    }

    /// A page Mace never answered (it was restarted, say) isn't waited for forever.
    fn give_up_on_lost_page(&mut self) {
        let b = &mut self.browser;
        if b.asked.is_some_and(|at| at.elapsed() >= PAGE_TIMEOUT)
            && let Some(cursor) = b.waiting.clone()
        {
            let (place, sort) = (b.place.clone(), b.sort);
            if cursor.is_none() && !b.list.is_empty() {
                b.waiting = None; // a refresh: what's there stays
                return;
            }
            self.take_page(&ServerPage { place, sort, cursor, error: "No answer; try again".into(), ..Default::default() });
        }
    }

    fn join(&mut self, actions: &mut Vec<Action>, me: &str, server: &PublicServer) {
        let target = format!("{} {}", self.browser.place, server.id);
        self.run(actions, &["start", me, &target]);
        self.say("Joining server…");
        self.page = None;
    }

    fn servers(&mut self, ui: &mut EUi, c: Colors, d: &Snapshot, actions: &mut Vec<Action>) {
        let Some(me) = d.me() else { return };
        let Some(game) = me.server.clone() else {
            if self.page == Some(Card::Servers) {
                self.page = None;
            }
            return;
        };
        let here = game.job.clone();
        if self.browser.place != game.place {
            self.browse(actions, &game.place);
        }
        self.give_up_on_lost_page();
        // quick picks, from what's loaded; then the order
        let others: Vec<PublicServer> = self.browser.list.iter().filter(|s| s.id != here).cloned().collect();
        let emptiest = others.iter().filter(|s| s.playing > 0).min_by_key(|s| s.playing).cloned();
        let fullest = others.iter().filter(|s| s.playing < s.max).max_by_key(|s| s.playing).cloned();
        ui.horizontal_wrapped(|ui| {
            for (label, pick) in [("Emptiest", emptiest), ("Fullest", fullest)] {
                let response = ui.add_enabled_ui(pick.is_some(), |ui| text_button(ui, c, label, false)).inner;
                if response.clicked()
                    && let Some(server) = pick
                {
                    self.join(actions, &me.id, &server);
                }
            }
        });
        ui.horizontal(|ui| {
            for (label, sort) in [("Most players", Sort::Most), ("Fewest players", Sort::Fewest)] {
                if text_button(ui, c, label, self.browser.sort == sort).clicked() && self.browser.sort != sort {
                    self.browser.sort = sort;
                    self.browser.list.clear();
                    self.ask_page(actions, None);
                }
            }
        });
        ui.add_space(4.0);

        if self.browser.list.is_empty() {
            if !self.browser.error.is_empty() {
                small(ui, c, &self.browser.error.clone());
            } else if self.browser.waiting.is_some() {
                small(ui, c, "Loading servers…");
            } else {
                small(ui, c, "No open servers");
            }
            return;
        }
        let mut chosen = None;
        let mut more = false;
        let height = (ui.max_rect().bottom() - ui.cursor().top()).max(120.0);
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for s in &self.browser.list {
                if server_row(ui, c, s, s.id == here).clicked() && s.id != here {
                    chosen = Some(s.clone());
                }
            }
            if self.browser.next.is_some() {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                if self.browser.waiting.is_some() {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Loading more…", regular(12.5), c.subtext);
                } else if !self.browser.error.is_empty() {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, &self.browser.error, regular(12.5), c.subtext);
                }
                // reaching the end loads the next page
                let due = self.browser.retry.is_none_or(|at| Instant::now() >= at);
                if ui.is_rect_visible(rect) && self.browser.waiting.is_none() && due {
                    more = true;
                }
            }
        });
        if more {
            let cursor = self.browser.next.clone();
            self.ask_page(actions, cursor);
        }
        if let Some(server) = chosen {
            self.join(actions, &me.id, &server);
        }
    }

    // -- toasts

    /// At the top of the game, sliding down; newest first, three at most.
    fn draw_toasts(&mut self, ctx: &egui::Context, c: Colors, screen: Rect) {
        self.toasts.retain(|t| t.at.elapsed().as_secs_f32() < TOAST_SECONDS);
        if self.toasts.is_empty() {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("mace-toasts")));
        let mut edge = screen.min.y + TOAST_TOP;
        for t in self.toasts.iter().rev().take(3) {
            let age = t.at.elapsed().as_secs_f32();
            let fade = ((TOAST_SECONDS - age) / 0.4).clamp(0.0, 1.0) * ease(age / 0.25).min(1.0);
            let appear = ease(age / 0.25);
            let wrap = 440.0;
            let head = painter.layout(t.title.clone(), bold(14.0), c.text.gamma_multiply(fade), wrap);
            let body = (!t.body.is_empty())
                .then(|| painter.layout(plain_location(&t.body), regular(12.5), c.subtext.gamma_multiply(fade), wrap));
            let inner = vec2(head.size().x.max(body.as_ref().map_or(0.0, |b| b.size().x)),
                             head.size().y + body.as_ref().map_or(0.0, |b| b.size().y + 2.0));
            let size = inner + vec2(40.0, 28.0);
            let top = edge - (1.0 - appear) * (size.y + TOAST_TOP + 8.0);
            let rect = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);
            let mut lift = shadow();
            lift.color = lift.color.gamma_multiply(fade);
            painter.add(lift.as_shape(rect, CornerRadius::same(RADIUS)));
            painter.rect_filled(rect, CornerRadius::same(RADIUS), c.background.gamma_multiply(fade));
            let mut at = rect.min + vec2(20.0, 14.0);
            let head_height = head.size().y;
            painter.galley(at, head, c.text);
            at.y += head_height + 2.0;
            if let Some(body) = body {
                painter.galley(at, body, c.subtext);
            }
            edge = rect.max.y + 8.0;
        }
    }
}

fn server_row(ui: &mut EUi, c: Colors, s: &PublicServer, here: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if here {
        ui.painter().rect_filled(rect, CornerRadius::same(INNER_RADIUS), c.hover.lerp_to_gamma(c.text, 0.08));
    } else {
        row_back(ui, c, rect, response.hovered());
    }
    let inner = rect.shrink2(vec2(14.0, 11.0));
    // fullness: a bar and the count
    let bar = Rect::from_min_size(inner.min + vec2(0.0, 4.0), vec2(72.0, 6.0));
    ui.painter().rect_filled(bar, CornerRadius::same(3), c.hover.lerp_to_gamma(c.text, 0.12));
    let filled = if s.max > 0 { (s.playing as f32 / s.max as f32).clamp(0.0, 1.0) } else { 0.0 };
    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * filled, bar.height())), CornerRadius::same(3), c.accent);
    ui.painter().text(pos2(bar.min.x, inner.max.y), Align2::LEFT_BOTTOM, format!("{}/{}", s.playing, s.max), regular(12.5), c.subtext);
    // the server's id; under it your ping and its place, when one of your accounts has been there
    let mut facts: Vec<String> = s.ping.map(|ping| format!("~{ping} ms")).into_iter().collect();
    facts.extend(s.location.as_deref().map(plain_location).filter(|p| !p.is_empty()));
    let facts = facts.join(" · ");
    let middle = pos2(inner.min.x + 96.0, inner.center().y);
    // up to the row's end, or to "Current"
    let width = inner.max.x - middle.x - if here { 72.0 } else { 0.0 };
    let painter = ui.painter();
    let id_at = if facts.is_empty() { 0.0 } else { -8.0 };
    for (text, font, color, dy) in [(s.id.as_str(), regular(13.5), c.text, id_at), (facts.as_str(), regular(12.5), c.subtext, 9.0)] {
        if !text.is_empty() {
            let galley = line(painter, text, font, color, width);
            painter.galley(middle + vec2(0.0, dy - galley.size().y / 2.0), galley, color);
        }
    }
    if here {
        ui.painter().text(pos2(inner.max.x, inner.center().y), Align2::RIGHT_CENTER, "Current", bold(12.5), c.text);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_are_dropped_from_places() {
        assert_eq!(plain_location("🇩🇪 Frankfurt am Main, Hesse, DE"), "Frankfurt am Main, Hesse, DE");
        assert_eq!(plain_location("Paris"), "Paris");
        assert_eq!(plain_location("Server in 🇩🇪 Frankfurt"), "Server in Frankfurt");
    }

    #[test]
    fn statuses_read_like_the_old_panel() {
        let mut a = Account { running: true, fps: Some(144), ..Default::default() };
        assert_eq!(status(&a, None), "not in a game");
        a.server = Some(mace_proto::Server { job: "j".into(), name: Some("Obby".into()), ..Default::default() });
        assert_eq!(status(&a, Some("j")), "here · 144 FPS");
        assert_eq!(status(&a, Some("k")), "in Obby · 144 FPS");
        a.launch = Some("starting".into());
        assert_eq!(status(&a, Some("j")), "starting…");
    }
}

#[cfg(test)]
mod clicks {
    use super::*;
    use egui::Pos2;
    use mace_proto::Node;

    fn snapshot(toasts: Vec<(String, String)>) -> Snapshot {
        let me = Account { id: "main".into(), name: "Main".into(), running: true, ..Default::default() };
        Snapshot {
            connected: true, config: Some(Config { me: "main".into(), ..Default::default() }),
            state: Some(Arc::new(State { now: 7200.0, accounts: vec![me], games: vec![Game {
                universe: "1".into(), place: "1537690962".into(), name: "Bee Swarm Simulator".into(),
                account: "main".into(), when: 0.0 }] })),
            avatars: HashMap::new(),
            pages: Vec::new(), done: Vec::new(), toasts,
            plugins: Vec::new(), menus: HashMap::new(), copies: Vec::new(), close: false,
        }
    }

    fn frame(ctx: &egui::Context, ui: &mut Ui, progress: f32, events: Vec<egui::Event>,
             toasts: Vec<(String, String)>) -> Vec<Action> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let data = snapshot(toasts);
        let output = ctx.run_ui(raw, |root| actions = ui.show(root, progress, &data));
        let mut deltas = output.textures_delta;
        deltas.clear();
        actions
    }

    fn click(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    fn clicked(ctx: &egui::Context, ui: &mut Ui, at: Pos2) -> Vec<Action> {
        frame(ctx, ui, 1.0, vec![egui::Event::PointerMoved(at)], vec![]);
        frame(ctx, ui, 1.0, vec![click(at, true)], vec![]);
        frame(ctx, ui, 1.0, vec![click(at, false)], vec![])
    }

    #[test]
    fn a_click_on_the_game_is_the_games_and_closes_nothing() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui { page: Some(Card::Alts), ..Default::default() };
        for _ in 0..3 {
            frame(&ctx, &mut ui, 1.0, vec![], vec![]);
        }
        let game = pos2(300.0, 200.0);
        assert!(!ui.hits.iter().any(|r| r.contains(game)));
        for mine in [ui.spots["alts"].center(), ui.spots["page:alts"].center()] {
            assert!(ui.hits.iter().any(|r| r.contains(mine)));
        }
        assert!(!closes(&clicked(&ctx, &mut ui, game)));
        assert!(ui.page == Some(Card::Alts));
        // sliding out, or closed, it's in nobody's way
        ui.folding = true;
        frame(&ctx, &mut ui, 0.5, vec![], vec![]);
        assert!(ui.hits.is_empty());
        frame(&ctx, &mut ui, 0.0, vec![], vec![]);
        assert!(ui.hits.is_empty());
    }

    /// Frames one sixtieth of a second apart, `n` of them after the events.
    fn run_at(ctx: &egui::Context, ui: &mut Ui, clock: &mut f64, events: Vec<egui::Event>, n: usize) -> Vec<Action> {
        let mut all = Vec::new();
        let mut events = Some(events);
        for _ in 0..n {
            *clock += 1.0 / 60.0;
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(*clock),
                                       events: events.take().unwrap_or_default(), ..Default::default() };
            let data = snapshot(vec![]);
            let mut deltas = ctx.run_ui(raw, |root| all.extend(ui.show(root, 1.0, &data))).textures_delta;
            deltas.clear();
        }
        all
    }

    fn closes(actions: &[Action]) -> bool {
        actions.iter().any(|a| matches!(a, Action::Close))
    }

    #[test]
    fn leaving_a_server_closes_the_pages_and_a_new_one_loads_its_own_list() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        let run = |ui: &mut Ui, data: &Snapshot| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            let mut actions = Vec::new();
            // the dock itself is closed
            let mut deltas = ctx.run_ui(raw, |root| actions = ui.show(root, 0.0, data)).textures_delta;
            deltas.clear();
            actions
        };
        let at = |server: Option<(&str, &str)>| {
            let mut data = snapshot(vec![]);
            let mut state = (**data.state.as_ref().unwrap()).clone();
            state.accounts[0].server = server.map(|(place, job)| mace_proto::Server { place: place.into(), job: job.into(), ..Default::default() });
            data.state = Some(Arc::new(state));
            data.plugins = vec![PluginButton { plugin: "p".into(), id: "b".into(), icon: "star".into(), tip: "P".into(), badge: None, idle: false }];
            data.config.as_mut().unwrap().pins = ["servers", "plugin:p/b"].map(|id| Pin { id: id.into(), x: 50.0, y: 50.0, ..Default::default() }).into();
            data
        };
        let asked = |actions: &[Action]| actions.iter().filter_map(|a| match a {
            Action::Send(ToMace::Servers { place, .. }) => Some(place.clone()),
            _ => None,
        }).collect::<Vec<_>>();
        // left out in a game before this one: not here
        assert!(asked(&run(&mut ui, &at(Some(("1", "a"))))).is_empty());
        assert!(!ui.is_shown("servers") && ui.is_shown("plugin:p/b"));
        // out, it loads by itself, once
        ui.toggle_shown("servers", &mut Vec::new());
        assert!(ui.is_shown("servers"));
        assert_eq!(asked(&run(&mut ui, &at(Some(("1", "a"))))), ["1"]);
        assert!(asked(&run(&mut ui, &at(Some(("1", "a"))))).is_empty());
        // another server: closed here, though still pinned for the other games
        let actions = run(&mut ui, &at(Some(("2", "b"))));
        assert!(!ui.is_shown("servers") && ui.is_shown("plugin:p/b") && sent_pins(&actions).is_none());
        ui.toggle_shown("servers", &mut Vec::new());
        assert_eq!(asked(&run(&mut ui, &at(Some(("2", "b"))))), ["2"]);
        // leaving closes it too, and the page on the bar
        ui.page = Some(Card::Alts);
        run(&mut ui, &at(None));
        assert!(!ui.is_shown("servers") && ui.page.is_none());
    }

    #[test]
    fn an_icon_opens_its_page_over_it_and_closes_it() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let (mut ui, mut clock) = (Ui::default(), 0.0);
        run_at(&ctx, &mut ui, &mut clock, vec![], 2);
        assert!(!ui.spots.contains_key("servers"), "not in a game: no servers to list");
        let narrow = ui.spots["alts"].width();
        let at = ui.spots["alts"].center();
        let tap = |ui: &mut Ui, clock: &mut f64, at: Pos2| {
            run_at(&ctx, ui, clock, vec![egui::Event::PointerMoved(at)], 1);
            run_at(&ctx, ui, clock, vec![click(at, true)], 1);
            run_at(&ctx, ui, clock, vec![click(at, false)], 20)
        };
        assert!(!closes(&tap(&mut ui, &mut clock, at)));
        assert!(ui.page == Some(Card::Alts));
        assert!(ui.spots["alts"].width() > narrow + 20.0, "it shows its name");
        let page = ui.spots["page:alts"];
        assert_eq!(page.max.y, 800.0 - BAR_BOTTOM - BAR_HEIGHT - PAGE_GAP);
        // folded away by the white bar: the page is still there for the next time
        let grip = pos2(640.0, 800.0 - BAR_BOTTOM - BAR_HEIGHT + 7.0);
        assert!(closes(&tap(&mut ui, &mut clock, grip)));
        assert!(ui.page == Some(Card::Alts));
        ui.opened();
        run_at(&ctx, &mut ui, &mut clock, vec![], 2);
        let at = ui.spots["alts"].center();
        tap(&mut ui, &mut clock, at);
        assert!(ui.page.is_none());
    }

    #[test]
    fn the_bar_is_dragged_snaps_back_and_goes_home() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let (mut ui, mut clock) = (Ui::default(), 0.0);
        run_at(&ctx, &mut ui, &mut clock, vec![], 2);
        let drag = |ui: &mut Ui, clock: &mut f64, from: Pos2, by: egui::Vec2| {
            run_at(&ctx, ui, clock, vec![egui::Event::PointerMoved(from)], 1);
            let mut all = run_at(&ctx, ui, clock, vec![click(from, true)], 1);
            for i in 1..=10 {
                all.extend(run_at(&ctx, ui, clock, vec![egui::Event::PointerMoved(from + by * (i as f32 / 10.0))], 1));
            }
            // held still before it's let go
            all.extend(run_at(&ctx, ui, clock, vec![], 20));
            all.extend(run_at(&ctx, ui, clock, vec![click(from + by, false)], 2));
            all
        };
        // by an icon, which isn't clicked by it
        let from = ui.spots["alts"].center();
        let actions = drag(&mut ui, &mut clock, from, vec2(-200.0, -500.0));
        assert!(!closes(&actions) && ui.page.is_none());
        assert_eq!(sent_pins(&actions), Some(vec!["bar".to_string()]));
        assert!((ui.spots["alts"].center() - (from + vec2(-200.0, -500.0))).length() < 1.0);
        // up there its pages hang under it
        let at = ui.spots["alts"].center();
        run_at(&ctx, &mut ui, &mut clock, vec![click(at, true)], 1);
        run_at(&ctx, &mut ui, &mut clock, vec![click(at, false)], 20);
        assert!(ui.spots["page:alts"].min.y > ui.spots["alts"].max.y);
        ui.page = None;
        run_at(&ctx, &mut ui, &mut clock, vec![], 20);
        // a double click on its white bar sends it home
        let grip = pos2((ui.spots["home"].min.x + ui.spots["settings"].max.x) / 2.0, ui.spots["home"].min.y + 7.0);
        run_at(&ctx, &mut ui, &mut clock, vec![egui::Event::PointerMoved(grip)], 1);
        let mut actions = Vec::new();
        for pressed in [true, false, true, false] {
            actions.extend(run_at(&ctx, &mut ui, &mut clock, vec![click(grip, pressed)], 1));
        }
        actions.extend(run_at(&ctx, &mut ui, &mut clock, vec![], 40));
        assert!(!closes(&actions));
        assert_eq!(sent_pins(&actions), Some(vec![]));
        assert!((ui.spots["alts"].center() - from).length() < 1.0);
        // a little nudge snaps back
        drag(&mut ui, &mut clock, from, vec2(12.0, -12.0));
        assert!(ui.moved.is_none() && (ui.spots["alts"].center() - from).length() < 1.0);
    }

    #[test]
    fn a_page_dragged_by_its_top_comes_off_the_bar() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let (mut ui, mut clock) = (Ui { page: Some(Card::Games), ..Default::default() }, 0.0);
        run_at(&ctx, &mut ui, &mut clock, vec![], 20);
        let was = ui.spots["page:games"].min;
        let from = was + vec2(60.0, 30.0);
        run_at(&ctx, &mut ui, &mut clock, vec![egui::Event::PointerMoved(from)], 1);
        run_at(&ctx, &mut ui, &mut clock, vec![click(from, true)], 1);
        for i in 1..=10 {
            run_at(&ctx, &mut ui, &mut clock, vec![egui::Event::PointerMoved(from + vec2(-15.0, -30.0) * i as f32)], 1);
        }
        run_at(&ctx, &mut ui, &mut clock, vec![click(from + vec2(-150.0, -300.0), false)], 2);
        assert!(ui.is_shown("games") && ui.page.is_none());
        assert!((ui.spots["page:games"].min - (was + vec2(-150.0, -300.0))).length() < 8.0);
    }

    #[test]
    fn a_recent_game_starts_here() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui { page: Some(Card::Games), ..Default::default() };
        frame(&ctx, &mut ui, 1.0, vec![], vec![]);
        frame(&ctx, &mut ui, 1.0, vec![], vec![]);
        // the first row, under the page's top
        let at = ui.spots["page:games"].min + vec2(100.0, 56.0 + 12.0 + 28.0);
        let actions = clicked(&ctx, &mut ui, at);
        let ran: Vec<&Vec<String>> = actions.iter().filter_map(|a| match a {
            Action::Send(ToMace::Run { args, .. }) => Some(args),
            _ => None,
        }).collect();
        assert_eq!(ran, [&vec!["start".to_string(), "main".into(), "roblox://experiences/start?placeId=1537690962".into()]]);
        assert!(!closes(&actions) && ui.page.is_none());
        assert_eq!(ago(0.0, 7200.0), "2 h ago");
    }

    fn server_page(cursor: Option<&str>, next: Option<&str>, ids: &[&str], error: &str) -> ServerPage {
        ServerPage {
            place: "1818".into(), cursor: cursor.map(String::from), next: next.map(String::from), error: error.into(),
            list: ids.iter().map(|id| PublicServer { id: id.to_string(), ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_page_that_fails_doesnt_end_the_server_list() {
        let mut ui = Ui { browser: Browser { place: "1818".into(), ..Default::default() }, ..Default::default() };
        let mut actions = Vec::new();
        ui.ask_page(&mut actions, None);
        ui.take_page(&server_page(None, Some("two"), &["a"], ""));
        ui.ask_page(&mut actions, Some("two".into()));
        ui.take_page(&server_page(Some("two"), None, &[], "Rate limited; try again shortly"));
        assert_eq!(ui.browser.next.as_deref(), Some("two"), "the same page is still to come");
        assert!(ui.browser.waiting.is_none() && ui.browser.retry.is_some());
        assert_eq!(ui.browser.list.len(), 1);
        // asked again, it carries on
        ui.ask_page(&mut actions, Some("two".into()));
        ui.take_page(&server_page(Some("two"), None, &["b"], ""));
        assert_eq!(ui.browser.list.len(), 2);
        assert!(ui.browser.next.is_none() && ui.browser.error.is_empty() && ui.browser.retry.is_none());
    }

    #[test]
    fn a_page_never_answered_is_given_up_on() {
        let mut ui = Ui { browser: Browser { place: "1818".into(), ..Default::default() }, ..Default::default() };
        let mut actions = Vec::new();
        let long_ago = Instant::now().checked_sub(PAGE_TIMEOUT).unwrap();
        ui.ask_page(&mut actions, None);
        ui.give_up_on_lost_page();
        assert!(ui.browser.waiting.is_some(), "it has only just been asked for");
        ui.browser.asked = Some(long_ago);
        ui.give_up_on_lost_page();
        assert!(ui.browser.waiting.is_none() && !ui.browser.error.is_empty());
        ui.ask_page(&mut actions, None);
        ui.take_page(&server_page(None, Some("two"), &["a"], ""));
        ui.ask_page(&mut actions, Some("two".into()));
        ui.browser.asked = Some(long_ago);
        ui.give_up_on_lost_page();
        assert!(ui.browser.waiting.is_none());
        assert_eq!(ui.browser.next.as_deref(), Some("two"));
        // a refresh that's lost leaves the list as it was
        ui.ask_page(&mut actions, None);
        ui.browser.asked = Some(long_ago);
        ui.give_up_on_lost_page();
        assert!(ui.browser.waiting.is_none());
        assert_eq!(ui.browser.list.len(), 1);
    }

    #[test]
    fn toasts_show_while_closed_and_go() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        assert!(!ui.has_toasts());
        frame(&ctx, &mut ui, 0.0, vec![], vec![("Joined Obby".into(), "Server in Paris".into())]);
        assert!(ui.has_toasts());
        ui.toasts[0].at -= std::time::Duration::from_secs_f32(TOAST_SECONDS + 0.1);
        frame(&ctx, &mut ui, 0.0, vec![], vec![]);
        assert!(!ui.has_toasts());
    }

    fn sent_plugin(actions: &[Action]) -> Vec<(String, String, Option<serde_json::Value>)> {
        actions.iter().filter_map(|a| match a {
            // the room it has is said along the way; these tests are about the rest
            Action::Send(ToMace::Plugin { what, .. }) if what == "size" => None,
            Action::Send(ToMace::Plugin { key, what, value, .. }) =>
                Some((key.clone(), what.clone(), if what == "open" { None } else { value.clone() })),
            _ => None,
        }).collect()
    }

    #[test]
    fn the_plugins_button_puts_widgets_on_screen_and_takes_them_off() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        let mut data = snapshot(vec![]);
        data.plugins = vec![PluginButton { plugin: "p".into(), id: "b".into(), icon: "star".into(), tip: "P".into(), badge: None, idle: false }];
        let run = |ui: &mut Ui, events: Vec<egui::Event>, data: &Snapshot| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))), events,
                                       ..Default::default() };
            let mut actions = Vec::new();
            let mut deltas = ctx.run_ui(raw, |root| actions = ui.show(root, 1.0, data)).textures_delta;
            deltas.clear();
            actions
        };
        let tap = |ui: &mut Ui, at: Pos2, data: &Snapshot| {
            run(ui, vec![egui::Event::PointerMoved(at)], data);
            run(ui, vec![click(at, true)], data);
            run(ui, vec![click(at, false)], data)
        };
        run(&mut ui, vec![], &data);
        let icon = ui.spots["plugins"].center();
        tap(&mut ui, icon, &data);
        assert!(ui.page == Some(Card::Plugins));
        run(&mut ui, vec![], &data);
        // its first row: the plugin's widget goes on screen, and the plugin hears its menu is showing
        let row = ui.spots["page:plugins"].min + vec2(100.0, 56.0 + 12.0 + 26.0);
        let actions = tap(&mut ui, row, &data);
        assert_eq!(sent_pins(&actions), Some(vec!["plugin:p/b".to_string()]));
        assert!(ui.is_shown("plugin:p/b"));
        assert_eq!(sent_plugin(&actions), [(String::new(), "open".to_string(), None)]);
        // the plugin has nothing to show: its widget goes, and the plugin hears that
        data.plugins[0].idle = true;
        assert_eq!(sent_plugin(&run(&mut ui, vec![], &data)), [(String::new(), "close".to_string(), None)]);
        data.plugins[0].idle = false;
        run(&mut ui, vec![], &data);
        // off again from the list: kept where it was, hidden
        let actions = tap(&mut ui, row, &data);
        assert_eq!(sent_pins(&actions), Some(vec!["plugin:p/b".to_string()]));
        assert!(ui.is_pinned("plugin:p/b") && !ui.is_shown("plugin:p/b"));
        assert_eq!(sent_plugin(&actions), [(String::new(), "close".to_string(), None)]);
    }

    /// One block of a plugin's menu, drawn at the top left of a 300-point column.
    fn block(ctx: &egui::Context, ui: &mut Ui, node: &Node, events: Vec<egui::Event>) -> Vec<Action> {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))), events,
                                   ..Default::default() };
        let data = snapshot(vec![]);
        let mut actions = Vec::new();
        let at = PluginAt { plugin: "p", button: "b", arrived: Instant::now() };
        let mut deltas = ctx.run_ui(raw, |root| {
            egui::Area::new(egui::Id::unique("block")).order(egui::Order::Foreground).fade_in(false).constrain(false).fixed_pos(Pos2::ZERO).show(root.ctx(), |area| {
                area.set_width(300.0);
                ui.block(area, Colors::of(&Theme::default()), &data, node, &at, "0", &mut actions);
            });
        }).textures_delta;
        deltas.clear();
        actions
    }

    fn click_block(ctx: &egui::Context, ui: &mut Ui, node: &Node, at: Pos2) -> Vec<Action> {
        block(ctx, ui, node, vec![]);
        block(ctx, ui, node, vec![egui::Event::PointerMoved(at)]);
        block(ctx, ui, node, vec![click(at, true)]);
        block(ctx, ui, node, vec![click(at, false)])
    }

    #[test]
    fn plugin_controls_say_what_was_done() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        let button = Node::Button { label: "Go".into(), style: "primary".into(), size: String::new(), icon: Some("bolt".into()), key: Some("k1".into()) };
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &button, pos2(12.0, 18.0))), [("k1".into(), "click".into(), None)]);
        let toggle = Node::Toggle { label: "Loud".into(), value: false, key: Some("k2".into()) };
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &toggle, pos2(150.0, 20.0))),
                   [("k2".into(), "change".into(), Some(serde_json::Value::Bool(true)))]);
        let row = Node::Row { icon: Some("star".into()), image: None, title: "A row".into(), subtitle: Some("under".into()),
                              key: Some("k3".into()), trailing: None };
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &row, pos2(150.0, 28.0))), [("k3".into(), "click".into(), None)]);
        // no key: nothing to say
        let inert = Node::Button { label: "Off".into(), style: String::new(), size: String::new(), icon: None, key: None };
        assert!(sent_plugin(&click_block(&ctx, &mut ui, &inert, pos2(12.0, 18.0))).is_empty());
        // typing, then Enter
        let input = Node::Input { placeholder: "Say".into(), value: String::new(), key: Some("k4".into()) };
        click_block(&ctx, &mut ui, &input, pos2(150.0, 18.0));
        block(&ctx, &mut ui, &input, vec![egui::Event::Text("hello".into())]);
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false,
                                       modifiers: Default::default() };
        assert!(ctx.egui_wants_keyboard_input());
        let actions = block(&ctx, &mut ui, &input, vec![enter]);
        assert_eq!(sent_plugin(&actions), [("k4".into(), "submit".into(), Some(serde_json::Value::String("hello".into())))]);
        // a click elsewhere (down and up at once, as the input filter tells it) gives the keyboard back
        click_block(&ctx, &mut ui, &input, pos2(150.0, 18.0));
        assert!(ctx.egui_wants_keyboard_input());
        let away = pos2(350.0, 250.0);
        block(&ctx, &mut ui, &input, vec![egui::Event::PointerMoved(away), click(away, true), click(away, false)]);
        block(&ctx, &mut ui, &input, vec![]);
        assert!(!ctx.egui_wants_keyboard_input());
    }

    #[test]
    fn every_icon_a_plugin_can_name_is_here() {
        assert_eq!(NAMED, &mace_proto::ICONS[..]);
        for name in mace_proto::ICONS {
            let icon = named_icon(name).unwrap();
            assert_eq!(icon.pixels(48).len(), 48 * 48, "{name}");
        }
        assert!(named_icon("nope").is_none());
    }

    #[test]
    fn a_plugin_menu_draws() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui { page: Some(Card::Plugin("notes".into(), "notes".into())), ..Default::default() };
        let mut data = snapshot(vec![]);
        data.plugins = vec![PluginButton { plugin: "notes".into(), id: "notes".into(), icon: "sticky_note_2".into(),
                                           tip: "Notes".into(), badge: None, idle: false }];
        let menu: Menu = serde_json::from_str(r#"{"title":"Notes","subtitle":"Sample Obby","children":[
            {"type":"text","text":"The secret door is behind the waterfall.","style":"normal"},
            {"type":"input","placeholder":"Change the note","value":"x","key":"k1"},
            {"type":"button","label":"Clear","style":"danger","key":"k2"}]}"#).unwrap();
        data.menus.insert(("notes".into(), "notes".into()), (Arc::new(menu), Instant::now()));
        for _ in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                                       ..Default::default() };
            let mut deltas = ctx.run_ui(raw, |root| { ui.show(root, 1.0, &data); }).textures_delta;
            deltas.clear();
        }
    }

    fn sent_pins(actions: &[Action]) -> Option<Vec<String>> {
        actions.iter().rev().find_map(|a| match a {
            Action::Send(ToMace::Pins { pins }) => Some(pins.iter().map(|p| p.id.clone()).collect()),
            _ => None,
        })
    }

    #[test]
    fn a_drop_down_pinned_stays_and_its_plugin_keeps_drawing() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui { page: Some(Card::Plugin("p".into(), "b".into())), ..Default::default() };
        let mut data = snapshot(vec![]);
        data.plugins = vec![PluginButton { plugin: "p".into(), id: "b".into(), icon: "star".into(), tip: "P".into(), badge: None, idle: false }];
        let menu: Menu = serde_json::from_str(r#"{"title":"P","children":[{"type":"progress","value":5,"max":10,"rate":1}]}"#).unwrap();
        data.menus.insert(("p".into(), "b".into()), (Arc::new(menu), Instant::now()));
        let run = |ui: &mut Ui, progress: f32, events: Vec<egui::Event>, data: &Snapshot| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))), events,
                                       ..Default::default() };
            let mut actions = Vec::new();
            let mut deltas = ctx.run_ui(raw, |root| actions = ui.show(root, progress, data)).textures_delta;
            deltas.clear();
            actions
        };
        assert_eq!(sent_plugin(&run(&mut ui, 1.0, vec![], &data)), [(String::new(), "open".to_string(), None)]);
        // the pin, in the page's top right corner
        run(&mut ui, 1.0, vec![], &data);
        let page = ui.spots["page:plugin:p/b"];
        let pin = pos2(page.max.x - 10.0 - 16.0, page.min.y + 28.0);
        run(&mut ui, 1.0, vec![egui::Event::PointerMoved(pin)], &data);
        run(&mut ui, 1.0, vec![click(pin, true)], &data);
        let actions = run(&mut ui, 1.0, vec![click(pin, false)], &data);
        assert_eq!(sent_pins(&actions), Some(vec!["plugin:p/b".to_string()]));
        assert!(ui.page.is_none());
        // closed: still drawn, and the plugin still told it's showing (no "close")
        let actions = run(&mut ui, 0.0, vec![], &data);
        assert!(sent_plugin(&actions).is_empty(), "{:?}", sent_plugin(&actions));
        assert!(ui.is_pinned("plugin:p/b"));
        // Mace's copy of the pins comes back the same
        data.config.as_mut().unwrap().pins = ui.pins.clone();
        run(&mut ui, 0.0, vec![], &data);
        // unpinned (as another game's panel might): closed, so the plugin hears it's gone
        data.config.as_mut().unwrap().pins.clear();
        assert_eq!(sent_plugin(&run(&mut ui, 0.0, vec![], &data)), [(String::new(), "close".to_string(), None)]);
    }

    #[test]
    fn rows_grow_centre_and_overlays_reveal() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        // a block that grows pushes the button to the row's end (the column is 300 wide)
        let row: Node = serde_json::from_str(r#"{"type":"stack","direction":"row","children":[
            {"type":"stack","grow":true,"children":[{"type":"text","text":"A title","lines":1}]},
            {"type":"button","label":"","icon":"star","size":"medium","key":"end"}]}"#).unwrap();
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &row, pos2(300.0 - 18.0, 18.0))), [("end".into(), "click".into(), None)]);
        // a centred stack of buttons in a row (a player's controls) is as wide as its buttons: the title keeps its room
        let player: Node = serde_json::from_str(r#"{"type":"stack","direction":"row","children":[
            {"type":"stack","grow":true,"children":[{"type":"text","text":"A title","lines":1}]},
            {"type":"stack","direction":"row","align":"center","children":[
                {"type":"button","label":"","icon":"star","size":"medium","key":"controls"}]}]}"#).unwrap();
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &player, pos2(300.0 - 18.0, 18.0))),
                   [("controls".into(), "click".into(), None)]);
        let Node::Stack { children, .. } = &player else { panic!() };
        let widths = ui.row_widths(&egui::Ui::new(ctx.clone(), egui::Id::unique("m"), egui::UiBuilder::new()),
                                   Colors::of(&Theme::default()), children, 300.0, 8.0);
        assert_eq!(widths, [300.0 - 8.0 - 36.0, 36.0]);
        // centred: in the middle
        let centred: Node = serde_json::from_str(r#"{"type":"stack","direction":"row","align":"center","children":[
            {"type":"button","label":"","icon":"star","size":"medium","key":"mid"}]}"#).unwrap();
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &centred, pos2(150.0, 18.0))), [("mid".into(), "click".into(), None)]);
        assert!(sent_plugin(&click_block(&ctx, &mut ui, &centred, pos2(18.0, 18.0))).is_empty());
        // revealed on hover: over the picture, the button on it is there to click
        let overlay: Node = serde_json::from_str(r#"{"type":"overlay","reveal":"hover","children":[
            {"type":"image","image":"none","size":"120"},
            {"type":"stack","direction":"row","align":"center","children":[
                {"type":"button","label":"","icon":"play_arrow","style":"primary","size":"huge","key":"play"}]}]}"#).unwrap();
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &overlay, pos2(60.0, 60.0))), [("play".into(), "click".into(), None)]);
        // a seek: the bar's middle is half of it
        let bar = Node::Progress { value: 0.0, max: 200.0, rate: 0.0, times: false, key: Some("seek".into()) };
        assert_eq!(sent_plugin(&click_block(&ctx, &mut ui, &bar, pos2(150.0, 6.0))),
                   [("seek".into(), "change".into(), Some(serde_json::json!(100.0)))]);
    }

    #[test]
    fn a_pinned_widget_closes_and_keeps_its_place() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut ui = Ui::default();
        let mut data = snapshot(vec![]);
        data.plugins = vec![PluginButton { plugin: "p".into(), id: "b".into(), icon: "star".into(), tip: "P".into(), badge: None, idle: false }];
        let menu: Menu = serde_json::from_str(r#"{"title":"P","children":[{"type":"text","text":"hi"}]}"#).unwrap();
        data.menus.insert(("p".into(), "b".into()), (Arc::new(menu), Instant::now()));
        let pin = Pin { id: "plugin:p/b".into(), x: 100.0, y: 100.0, w: 0.0, h: 0.0, hidden: false };
        data.config.as_mut().unwrap().pins = vec![pin];
        let run = |ui: &mut Ui, events: Vec<egui::Event>, data: &Snapshot| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))), events,
                                       ..Default::default() };
            let mut actions = Vec::new();
            let mut deltas = ctx.run_ui(raw, |root| actions = ui.show(root, 1.0, data)).textures_delta;
            deltas.clear();
            actions
        };
        run(&mut ui, vec![], &data);
        // its corner (a card with a title: the top right)
        let close = pos2(100.0 + 440.0 - 10.0 - 16.0, 100.0 + 28.0);
        run(&mut ui, vec![egui::Event::PointerMoved(close)], &data);
        run(&mut ui, vec![click(close, true)], &data);
        let actions = run(&mut ui, vec![click(close, false)], &data);
        assert!(ui.is_pinned("plugin:p/b") && !ui.is_shown("plugin:p/b"));
        let saved = actions.iter().find_map(|a| match a {
            Action::Send(ToMace::Pins { pins }) => Some(pins.clone()),
            _ => None,
        }).expect("saved");
        assert_eq!((saved[0].x, saved[0].y, saved[0].hidden), (100.0, 100.0, true));
    }
}
