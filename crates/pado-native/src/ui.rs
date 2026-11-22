//! The look every native screen shares: Pado's ink and ivory, as the old shell drew it
//! (`src/App.css`). Sizes, radii and gaps here are that stylesheet's, so the two shells match.
//!
//! Vermilion is kept for the mark and the cursor; what is pressed or chosen is ivory on ink.
use crate::i18n;
use crate::theme::{self, Palette, SEAL};
use gpui::{div, prelude::*, px, svg, *};
use std::borrow::Cow;

/// Text of the screens. Pretendard ships inside the app (`assets/fonts`), so Korean looks the same
/// on every machine.
pub const UI: &str = "Pretendard";
/// Code, paths and file badges.
pub const MONO: &str = "Consolas";
/// The space between panels, and how round their corners are.
pub const GAP: f32 = 8.;
/// Panels and sheets: large, soft corners.
pub const RADIUS: f32 = 14.;
/// Blocks inside a panel, a step smaller than the panel that holds them so the two corners look nested.
pub const CARD_RADIUS: f32 = 12.;
/// Standard interactive controls (inputs, ghost buttons, search bar).
pub const CONTROL_RADIUS: f32 = 8.;
/// Dense list rows, tree items, and status pills.
pub const ITEM_RADIUS: f32 = 6.;
/// Small buttons are capsules: half their height.
pub const CAPSULE: f32 = 14.;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];
    };
}
// Lucide's drawings (ISC, `assets/icons/LICENSE`), the set the old shell used, and Pado's mark.
icons!(
    "pado", "files", "sparkles", "layout-dashboard", "waypoints", "git-compare-arrows", "plug", "settings", "folder-open", "folder",
    "chevron-right", "chevron-down", "x", "minus", "square", "copy", "plus", "arrow-up", "search", "panel-left", "panel-right",
    "refresh-cw", "circle-stop", "check", "terminal", "bookmark", "list-checks", "bot", "panel-bottom", "code", "message-square", "box", "lock", "pencil", "globe",
    "pado-chart", "pado-tasks", "pado-memory", "pado-agents", "pado-mode-code", "pado-mode-board",
    "provider-codex", "provider-claude", "provider-antigravity", "provider-opencode",
);

/// The drawings and fonts built into the app: nothing is read from disk at run time.
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(name, _)| SharedString::from(*name)).collect())
    }
}
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Pretendard-Regular.otf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/Pretendard-SemiBold.otf").as_slice()),
    ]
}

pub fn pal() -> Palette {
    theme::palette()
}
pub fn c(value: u32) -> Rgba {
    gpui::rgb(value)
}

/// One of the built-in drawings, in one colour.
pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg().path(name).size(px(size)).flex_none().text_color(c(color))
}

/// Pado's mark: two waves forming a P, and the seal. Below 24px the seal is drawn larger so it
/// does not disappear.
pub fn mark(size: f32, color: u32, seal: u32) -> Div {
    let unit = size / 64.;
    let (x, y, w, h, r) = if size <= 24. { (49., 46., 12., 12., 2.) } else { (52.5, 50., 6., 8.5, 1.2) };
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .child(icon("pado", size, color))
        .child(div().absolute().left(px(x * unit)).top(px(y * unit)).w(px(w * unit)).h(px(h * unit)).rounded(px(r * unit)).bg(c(seal)))
}
pub fn brand_mark(size: f32) -> Div {
    mark(size, pal().accent, SEAL)
}

/// What a file is, as the old shell's small badge: a letter or two in the language's colour.
/// Colour here marks the language, as syntax colours do; the screens themselves stay ink and ivory.
pub fn file_kind(name: &str) -> (&'static str, u32) {
    let lower = name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "ts" | "tsx" | "mts" | "cts" => ("TS", 0x5b9bea),
        "js" | "jsx" | "mjs" | "cjs" => ("JS", 0xd8b94a),
        "py" | "pyi" => ("PY", 0x6fa8dc),
        "cs" => ("C#", 0xa88be0),
        "c" => ("C", 0x8ea6c8),
        "h" => ("H", 0x8ea6c8),
        "cpp" | "cc" | "cxx" => ("C++", 0x8ea6c8),
        "hpp" | "hh" => ("H++", 0x8ea6c8),
        "rs" => ("RS", 0xd98b62),
        "go" => ("GO", 0x6fc3d0),
        "java" => ("JV", 0xe07b5a),
        "kt" | "kts" => ("KT", 0xa88be0),
        "rb" => ("RB", 0xe0705a),
        "php" => ("PHP", 0x8f9bd6),
        "swift" => ("SW", 0xe0895a),
        "lua" => ("LUA", 0x6fa8dc),
        "json" | "jsonc" => ("{}", 0xd8b94a),
        "md" | "mdx" => ("MD", 0xa3a3a3),
        "html" | "htm" => ("<>", 0xe07b5a),
        "css" => ("#", 0x6fa8dc),
        "scss" | "sass" | "less" => ("#", 0xd17ba6),
        "yml" | "yaml" => ("YML", 0xb48bd9),
        "toml" => ("TML", 0xa3a3a3),
        "sh" | "bash" | "zsh" => (">_", 0x8fbf7f),
        "ps1" | "bat" | "cmd" => (">_", 0x6fa8dc),
        "sql" => ("SQL", 0xd8b94a),
        "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" => ("IMG", 0x8fbf7f),
        "lock" => ("LCK", 0x737373),
        _ => ("•", 0x737373),
    }
}
pub fn file_icon(name: &str) -> Div {
    let (label, color) = file_kind(name);
    // The colours were picked on ink; on paper they are deepened so they still read.
    let color = if theme::name() == "Pado Paper" { theme::deepen(color) } else { color };
    div()
        .w(px(18.))
        .flex_none()
        .flex()
        .justify_center()
        .font(font(MONO))
        .font_weight(FontWeight::BOLD)
        .text_size(px(if label.len() > 2 { 8. } else { 9.5 }))
        .text_color(c(color))
        .child(label)
}

/// A panel: the rounded surface everything sits on, separated from the window by surface contrast.
pub fn panel() -> Div {
    let p = pal();
    div().flex().flex_col().min_w(px(0.)).bg(c(p.panel)).rounded(px(RADIUS)).overflow_hidden()
}
pub fn panel_header() -> Div {
    div().h(px(38.)).flex_none().flex().items_center().gap(px(6.)).pl(px(14.)).pr(px(8.))
}
pub fn panel_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(pal().fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(text.into())
}
/// The heading of a part of a panel.
pub fn section(text: impl Into<SharedString>) -> Div {
    div().mt(px(6.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(pal().fg3)).child(text.into())
}
pub fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(c(pal().fg3)).line_height(px(20.)).child(text.into())
}

/// The one thing to press: ivory on ink.
pub fn primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(28.))
        .px(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .rounded(px(CAPSULE))
        .border_1()
        .border_color(c(0x00000000))
        .bg(c(p.accent))
        .text_color(c(p.accent_fg))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| s.bg(c(p.accent_hover)).shadow_sm())
        .focus(move |s| s.border_color(c(p.fg)))
        .active(move |s| s.bg(c(p.accent)).opacity(0.86))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// Something else that can be pressed: a calm raised surface with a subtle hairline.
pub fn secondary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(CAPSULE))
        .bg(c(p.raised))
        .border_1()
        .border_color(c(p.line))
        .text_color(c(p.fg2))
        .text_size(px(12.5))
        .hover(move |s| s.bg(c(p.hover)).border_color(c(p.line_strong)).text_color(c(p.fg)))
        .focus(move |s| s.border_color(c(p.accent)))
        .active(move |s| s.bg(c(p.sunken)).border_color(c(p.line_strong)).text_color(c(p.fg2)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// A quiet text/surface action that stays out of the way until hovered.
pub fn ghost(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(c(0x00000000))
        .text_color(c(p.fg2))
        .text_size(px(12.5))
        .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
        .focus(move |s| s.border_color(c(p.line_strong)))
        .active(move |s| s.bg(c(p.sunken)).text_color(c(p.fg)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// About how wide [`ghost`] draws `label`, for laying out a row before it is drawn: a Latin
/// letter about half as wide as a Hangul syllable.
pub fn ghost_width(label: &str) -> f32 {
    22. + label.chars().map(|ch| if ch.is_ascii() { 7. } else { 12.5 }).sum::<f32>()
}

/// How many buttons of these widths fit in `room` with `gap` between them, in order; when not all
/// do, room is kept for a "more" button `more` wide (and its gap) after the ones shown.
pub fn fitting(widths: &[f32], room: f32, gap: f32, more: f32) -> usize {
    let all: f32 = widths.iter().sum::<f32>() + gap * widths.len() as f32;
    if all <= room {
        return widths.len();
    }
    let mut used = more + gap;
    widths.iter().take_while(|w| {
        used += *w + gap;
        used <= room
    }).count()
}

/// An irreversible or dangerous action (discarding changes, deleting, dropping).
pub fn destructive(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(CAPSULE))
        .bg(c(p.err_bg))
        .border_1()
        .border_color(c(p.err_line))
        .text_color(c(p.err))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| s.border_color(c(p.err)))
        .focus(move |s| s.border_color(c(p.err)))
        .active(|s| s.opacity(0.84))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// Marks an interactive element as visually unavailable.
pub fn disabled(el: Stateful<Div>) -> Stateful<Div> {
    el.opacity(0.45).cursor(CursorStyle::Arrow)
}
/// A square button holding only a drawing; `on` is for one that shows a state.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, size: f32, on: bool) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .group("icon-button")
        .w(px(28.))
        .h(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(c(0x00000000))
        .when(on, |v| v.bg(c(p.raised)))
        .hover(move |s| s.bg(c(p.hover)))
        .focus(move |s| s.border_color(c(p.line_strong)))
        .active(move |s| s.bg(c(p.sunken)))
        .cursor(CursorStyle::PointingHand)
        .child(icon(name, size, if on { p.fg } else { p.fg3 }).group_hover("icon-button", move |s| s.text_color(c(p.fg))))
}
/// An on/off switch: a capsule with a knob that sits at the end it is on at. Ivory when on, so it
/// reads at a glance without a colour of its own.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let p = pal();
    let id: ElementId = id.into();
    div()
        .id(id.clone())
        .w(px(36.))
        .h(px(22.))
        .flex_none()
        .relative()
        .rounded(px(11.))
        .border_1()
        .border_color(c(if on { p.accent } else { p.line_strong }))
        .bg(c(if on { p.accent } else { p.sunken }))
        .hover(|s| s.opacity(0.92))
        .focus(move |s| s.border_color(c(p.fg)))
        .active(|s| s.opacity(0.84))
        .cursor(CursorStyle::PointingHand)
        .child(
            div()
                .absolute()
                .top(px(2.))
                .w(px(16.))
                .h(px(16.))
                .rounded(px(8.))
                .bg(c(if on { p.accent_fg } else { p.fg3 }))
                .shadow_sm()
                .with_animation(
                    SharedString::from(format!("switch-{id:?}-{}", on as usize)),
                    Animation::new(std::time::Duration::from_millis(140)).with_easing(ease_in_out),
                    move |el, delta| {
                        let x = if on { 2. + 14. * delta } else { 16. - 14. * delta };
                        el.left(px(x))
                    },
                ),
        )
}
/// A few choices side by side, one of them in force.
pub fn segmented() -> Div {
    let p = pal();
    div().flex().flex_none().p(px(3.)).rounded(px(10.)).bg(c(p.window)).border_1().border_color(c(p.line))
}
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(26.))
        .px(px(11.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .border_1()
        .border_color(c(if on { p.line_strong } else { 0x00000000 }))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(if on { p.fg } else { p.fg3 }))
        .when(on, |v| v.bg(c(p.raised)).shadow_sm())
        .when(!on, |v| v.hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).active(move |s| s.bg(c(p.sunken))))
        .focus(move |s| s.border_color(c(p.line_strong)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// A choice in a `segmented` row that is only a drawing: the same size as a word segment, with the
/// drawing a little larger than text so it reads at a glance. Its name is in its tooltip.
pub fn icon_segment(id: impl Into<ElementId>, name: &'static str, on: bool) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .group("icon-segment")
        .w(px(36.))
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        // The border is always there, clear when not chosen, so the chosen one is not larger by a pixel.
        .border_1()
        .border_color(c(if on { p.line_strong } else { 0x00000000 }))
        .when(on, |v| v.bg(c(p.raised)).shadow_sm())
        .when(!on, |v| v.hover(move |s| s.bg(c(p.hover))).active(move |s| s.bg(c(p.sunken))))
        .cursor(CursorStyle::PointingHand)
        .child(icon(name, 16., if on { p.fg } else { p.fg3 }).group_hover("icon-segment", move |s| s.text_color(c(p.fg))))
}
/// One end of a joined Apple-style stepper (− / value / +).
pub fn stepper_btn(id: impl Into<ElementId>, symbol: &'static str, enabled: bool) -> Stateful<Div> {
    let p = pal();
    let base = div()
        .id(id)
        .w(px(28.))
        .h(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(if enabled { p.fg2 } else { p.fg4 }));
    if enabled {
        base.hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
            .active(move |s| s.bg(c(p.sunken)))
            .cursor(CursorStyle::PointingHand)
            .child(symbol)
    } else {
        disabled(base).child(symbol)
    }
}
/// Monochrome provider icon without a surrounding tile, for compact inline controls.
pub fn provider_icon(kind: &str, size: f32, color: u32) -> AnyElement {
    let svg_name = match kind {
        "codex" => Some("provider-codex"),
        "claude" => Some("provider-claude"),
        "antigravity" => Some("provider-antigravity"),
        "opencode" => Some("provider-opencode"),
        _ => None,
    };
    if let Some(name) = svg_name {
        return icon(name, size, color).into_any_element();
    }
    let letter = initial(&crate::acp::label(kind));
    div().w(px(size)).h(px(size)).flex_none().flex().items_center().justify_center().text_color(c(color)).font_weight(FontWeight::BOLD).text_size(px(size * 0.72)).child(letter).into_any_element()
}
/// The letter an agent of the user's own is drawn with: the first of the name they gave it, so
/// two such agents look apart (their ids, `custom-1`, `custom-2`, would both give "1").
fn initial(name: &str) -> String {
    name.trim().trim_start_matches("custom-").chars().find(|c| c.is_alphanumeric()).map_or("•".to_string(), |c| c.to_uppercase().collect())
}
/// An agent's badge: its monochrome provider mark on the panel's raised surface, falling back
/// to an initial letter for custom ACP agents.
pub fn provider_tile(kind: &str, size: f32) -> Div {
    let p = pal();
    div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.28))
        .bg(c(p.raised))
        .child(provider_icon(kind, (size * 0.68).round(), p.fg2))
}
/// Tokens as people say them: 1,234 below ten thousand, 1.2만 above.
pub fn tokens_text(tokens: u64) -> String {
    if tokens < 10_000 {
        return format!("{tokens}");
    }
    let tenths = tokens / 1000;
    if tenths % 10 == 0 { i18n::tr!("widget.tokens.ten_thousands", v = tenths / 10) } else { i18n::tr!("widget.tokens.ten_thousands_tenths", v = tenths / 10, v2 = tenths % 10) }
}
/// How long from now, in a few words: 곧, 12분, 2시간 10분, 3일 4시간.
pub fn until_text(ms: u64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 1440, (minutes / 60) % 24, minutes % 60) {
        (0, 0, 0) => i18n::t("widget.until.soon").to_string(),
        (0, 0, m) => i18n::tr!("widget.until.minutes", m = m),
        (0, h, 0) => i18n::tr!("widget.until.hours", h = h),
        (0, h, m) => i18n::tr!("widget.until.hours_minutes", h = h, m = m),
        (d, 0, _) => i18n::tr!("widget.until.days", d = d),
        (d, h, _) => i18n::tr!("widget.until.days_hours", d = d, h = h),
    }
}
/// Seconds as 45초, 3분, 3분 20초.
pub fn seconds_text(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => i18n::tr!("widget.seconds.seconds", s = s),
        (m, 0) => i18n::tr!("widget.until.minutes", m = m),
        (m, s) => i18n::tr!("widget.seconds.minutes_seconds", m = m, s = s),
    }
}
/// One choice in a list, in one line: its name, what the record says of it at the right (short,
/// dimmer), and a check on the one in force. The whole row is the target.
pub fn picker_row_with(id: impl Into<ElementId>, name: impl Into<SharedString>, detail: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let detail: SharedString = detail.into();
    let p = pal();
    div()
        .id(id)
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(c(if on { p.line } else { 0x00000000 }))
        .text_size(px(12.5))
        .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
        .text_color(c(if on { p.fg } else { p.fg2 }))
        .when(on, |v| v.bg(c(p.panel)))
        .when(!on, |v| v.hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).active(move |s| s.bg(c(p.panel))))
        .cursor(CursorStyle::PointingHand)
        .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name.into()))
        .when(!detail.is_empty(), |v| v.child(div().flex_none().font(font(MONO)).text_size(px(11.)).font_weight(FontWeight::NORMAL).text_color(c(p.fg3)).whitespace_nowrap().child(detail.clone())))
        .child(div().w(px(14.)).flex_none().when(on, |v| v.child(icon("check", 14., p.fg))))
}
/// A small rounded label saying what state something is in.
pub fn pill(label: impl Into<SharedString>, color: u32) -> Div {
    div().flex_none().px(px(7.)).py(px(1.)).rounded(px(999.)).border_1().border_color(c(pal().line)).text_size(px(11.)).text_color(c(color)).whitespace_nowrap().child(label.into())
}
pub fn dot(color: u32) -> Div {
    div().w(px(6.)).h(px(6.)).flex_none().rounded(px(3.)).bg(c(color))
}
/// Where the wave is at `x` (0 to 1 across it) at time `t` (0 to 1, then round again): how far
/// above its middle line, from -1 to 1. It rolls to the right and a turn of `t` brings it back
/// to where it began, so the loop has no seam.
pub fn wave_height(x: f32, t: f32) -> f32 {
    ((x * 1.5 - t) * std::f32::consts::TAU).sin()
}
/// Pado at work: two layered waves rolling by with the vermilion seal riding the crest.
/// Echoes Pado's own mark so active work feels unmistakably Pado rather than a generic spinner.
pub fn wave(width: f32, height: f32) -> Div {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    const TURN: u128 = 1600;
    let t = (START.get_or_init(std::time::Instant::now).elapsed().as_millis() % TURN) as f32 / TURN as f32;
    let p = pal();
    {
        let el = div().w(px(width)).h(px(height)).flex_none();
        el.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let seal = (height * 0.34).clamp(3., 6.);
                    let swell = height * 0.19;
                    let middle = height - swell - 1.5;
                    let y_at = |x: f32, phase: f32, amp: f32| middle - amp * wave_height(x / width, (t + phase) % 1.0);
                    let stroke_w = (height / 9.).clamp(1.2, 1.9);

                    // Trailing secondary wave (Pado's second wave, muted).
                    let mut back = PathBuilder::stroke(px((stroke_w * 0.85).max(1.0)));
                    back.move_to(bounds.origin + point(px(0.), px(y_at(0., 0.36, swell * 0.65))));
                    let mut x = 1.;
                    while x <= width {
                        back.line_to(bounds.origin + point(px(x), px(y_at(x, 0.36, swell * 0.65))));
                        x += 1.;
                    }
                    if let Ok(back) = back.build() {
                        window.paint_path(back, c(p.fg4));
                    }

                    // Primary foreground wave.
                    let mut line = PathBuilder::stroke(px(stroke_w));
                    line.move_to(bounds.origin + point(px(0.), px(y_at(0., 0.0, swell))));
                    let mut x = 1.;
                    while x <= width {
                        line.line_to(bounds.origin + point(px(x), px(y_at(x, 0.0, swell))));
                        x += 1.;
                    }
                    if let Ok(line) = line.build() {
                        window.paint_path(line, c(p.accent));
                    }

                    // Vermilion seal riding the crest.
                    let at = width * 0.52;
                    let mut rider = fill(Bounds::new(bounds.origin + point(px(at - seal / 2.), px(y_at(at, 0.0, swell) - seal - 1.2)), size(px(seal), px(seal))), c(SEAL));
                    rider.corner_radii = Corners::all(px(seal / 4.));
                    window.paint_quad(rider);
                },
            )
            .size_full(),
        )
    }
}

/// A key, as on a keyboard.
pub fn kbd(label: impl Into<gpui::SharedString>) -> Div {
    let p = pal();
    div().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(c(p.raised)).border_1().border_color(c(p.line_strong)).font(font(MONO)).text_size(px(11.)).text_color(c(p.fg2)).child(label.into())
}
/// A bordered block inside a panel: a board item, an agent, a notice.
pub fn card() -> Div {
    let p = pal();
    div().flex().flex_col().gap(px(6.)).min_w(px(0.)).px(px(12.)).py(px(10.)).rounded(px(CARD_RADIUS)).border_1().border_color(c(p.line)).bg(c(p.sunken))
}

/// What a button with no words does, shown when the pointer rests on it.
pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = pal();
        div().px(px(8.)).py(px(4.)).rounded(px(6.)).bg(c(p.raised)).border_1().border_color(c(p.line_strong)).shadow_md().font(font(UI)).text_size(px(12.)).text_color(c(p.fg)).child(self.0.clone())
    }
}
/// The same with words made at run time.
pub fn tip_owned(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.clone().into())).into()
}
pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}

/// Asks the user in Windows' own dialog, titled in the window's language. gpui's `Window::prompt`
/// opens the same dialog but titles it "Info", "Warning" or "Critical" in English whatever the
/// language (gpui 0.2.2, `platform/windows/window.rs`), with no way to say otherwise. The answer
/// comes back as gpui's does: the index of the button pressed, nothing for Esc or the close box.
/// Elsewhere, and should the window have no handle, it is gpui's own prompt.
pub fn ask(window: &mut Window, level: PromptLevel, message: &str, detail: Option<&str>, answers: &[&str], cx: &mut App) -> futures_channel::oneshot::Receiver<usize> {
    #[cfg(windows)]
    if let Some(hwnd) = hwnd_of(window) {
        let title = match level {
            PromptLevel::Info => i18n::t("dialog.level.info"),
            PromptLevel::Warning => i18n::t("dialog.level.warning"),
            PromptLevel::Critical => i18n::t("dialog.level.critical"),
        };
        let (done, answer) = futures_channel::oneshot::channel();
        let (message, detail) = (message.to_string(), detail.map(String::from));
        let answers: Vec<String> = answers.iter().map(|a| a.to_string()).collect();
        // As gpui does it: on the window's thread, which the dialog's own loop keeps serving.
        cx.foreground_executor().spawn(async move {
            if let Some(n) = task_dialog(hwnd, level, title, &message, detail.as_deref(), &answers) {
                let _ = done.send(n);
            }
        }).detach();
        return answer;
    }
    window.prompt(level, message, detail, answers, cx)
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// The button a task dialog's answer names: buttons are numbered -1, -2, … in order, as gpui
/// numbers them; anything else (Esc, the close box) is no answer.
fn pressed_answer(pressed: i32, buttons: usize) -> Option<usize> {
    (pressed < 0).then(|| (-pressed - 1) as usize).filter(|&n| n < buttons)
}

/// Esc closes the dialog, and it opens over Pado's window rather than in the middle of the screen,
/// which on a wide screen can be far from where the user is looking.
#[cfg(windows)]
const DIALOG_FLAGS: windows_sys::Win32::UI::Controls::TASKDIALOG_FLAGS =
    windows_sys::Win32::UI::Controls::TDF_ALLOW_DIALOG_CANCELLATION | windows_sys::Win32::UI::Controls::TDF_POSITION_RELATIVE_TO_WINDOW;

#[cfg(windows)]
fn task_dialog(hwnd: isize, level: PromptLevel, title: &str, message: &str, detail: Option<&str>, answers: &[String]) -> Option<usize> {
    use windows_sys::Win32::UI::Controls::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (title, message, detail) = (wide(title), wide(message), detail.map(wide));
    let labels: Vec<Vec<u16>> = answers.iter().map(|a| wide(a)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = labels.iter().enumerate().map(|(i, label)| TASKDIALOG_BUTTON { nButtonID: -(i as i32) - 1, pszButtonText: label.as_ptr() }).collect();
    // SAFETY: every field is a number or a pointer, and zero is "not given" for each.
    let mut config: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
    config.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
    config.hwndParent = hwnd as _;
    config.dwFlags = DIALOG_FLAGS;
    config.pszWindowTitle = title.as_ptr();
    config.Anonymous1.pszMainIcon = match level {
        PromptLevel::Info => TD_INFORMATION_ICON,
        PromptLevel::Warning => TD_WARNING_ICON,
        PromptLevel::Critical => TD_ERROR_ICON,
    };
    config.pszMainInstruction = message.as_ptr();
    if let Some(detail) = &detail {
        config.pszContent = detail.as_ptr();
    }
    config.cButtons = buttons.len() as u32;
    config.pButtons = buttons.as_ptr();
    let mut pressed = 0;
    // SAFETY: the texts and buttons outlive the call, which returns only when the dialog closes.
    let result = unsafe { TaskDialogIndirect(&config, &mut pressed, std::ptr::null_mut(), std::ptr::null_mut()) };
    if result < 0 {
        return None;
    }
    pressed_answer(pressed, answers.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui exports a `test` of its own, which the glob above brings in; this is the standard one.
    #[core::prelude::v1::test]
    fn every_drawing_is_built_in_and_files_get_their_badge() {
        for name in ["pado", "files", "sparkles", "layout-dashboard", "waypoints", "git-compare-arrows", "plug", "settings", "x", "arrow-up"] {
            let bytes = Assets.load(name).unwrap().expect(name);
            assert!(bytes.starts_with(b"<svg"), "{name}");
        }
        assert!(Assets.load("no-such-drawing").unwrap().is_none());
        assert_eq!(file_kind("Store.TS").0, "TS");
        assert_eq!(file_kind("main.rs"), ("RS", 0xd98b62));
        assert_eq!(file_kind("a.tar.gz").0, "•");
        assert_eq!(file_kind("Makefile").0, "•");
        assert_eq!(fonts().len(), 2);
    }
    #[core::prelude::v1::test]
    fn a_dialog_answer_names_its_button_or_none() {
        assert_eq!((pressed_answer(-1, 2), pressed_answer(-2, 2)), (Some(0), Some(1)));
        // Esc or the close box (IDCANCEL), and a number no button has.
        assert_eq!((pressed_answer(2, 2), pressed_answer(-3, 2), pressed_answer(0, 2)), (None, None, None));
    }
    #[cfg(windows)]
    #[core::prelude::v1::test]
    fn a_dialog_opens_over_the_window_and_esc_closes_it() {
        use windows_sys::Win32::UI::Controls::*;
        assert_ne!(DIALOG_FLAGS & TDF_POSITION_RELATIVE_TO_WINDOW, 0);
        assert_ne!(DIALOG_FLAGS & TDF_ALLOW_DIALOG_CANCELLATION, 0);
    }
    #[core::prelude::v1::test]
    fn an_agent_of_ones_own_is_drawn_with_the_first_letter_of_its_name() {
        assert_eq!((initial("Hermes"), initial("pi"), initial(" 하늘")), ("H".to_string(), "P".to_string(), "하".to_string()));
        assert_eq!((initial("custom-1"), initial(""), initial("--")), ("1".to_string(), "•".to_string(), "•".to_string()));
    }
    #[core::prelude::v1::test]
    fn buttons_that_do_not_fit_leave_room_for_more() {
        assert_eq!(fitting(&[60., 60., 60.], 200., 6., 28.), 3);
        // 60+6 twice and the more button (28+6) fit in 170; a third does not.
        assert_eq!(fitting(&[60., 60., 60.], 170., 6., 28.), 2);
        assert_eq!(fitting(&[60., 60.], 20., 6., 28.), 0);
        assert!(ghost_width("Delete") < ghost_width("지우기기"));
    }
    #[core::prelude::v1::test]
    fn the_wave_rolls_right_and_loops_without_a_seam() {
        // A turn of time brings every point back to where it began.
        for x in [0., 0.3, 1.] {
            assert!((wave_height(x, 0.) - wave_height(x, 1.)).abs() < 1e-4);
            assert!(wave_height(x, 0.4).abs() <= 1.);
        }
        // A crest is at x = 1/6 at the start; a little later it is further right.
        assert!((wave_height(1. / 6., 0.) - 1.).abs() < 1e-4);
        assert!((wave_height(1. / 6. + 0.1 / 1.5, 0.1) - 1.).abs() < 1e-4);
    }
}
