//! The look every native screen shares: Pado's ink and ivory, as the old shell drew it
//! (`src/App.css`). Sizes, radii and gaps here are that stylesheet's, so the two shells match.
//!
//! Vermilion is kept for the mark and the cursor; what is pressed or chosen is ivory on ink.
use crate::theme::{self, Palette, SEAL};
use gpui::{div, prelude::*, px, svg, *};
use std::borrow::Cow;

/// Text of the screens. Pretendard ships inside the app (`assets/fonts`), so Korean looks the same
/// on every machine.
pub const UI: &str = "Pretendard";
/// Code, paths and file badges.
pub const MONO: &str = "Consolas";
/// The space between panels, and how round their corners are.
pub const GAP: f32 = 6.;
pub const RADIUS: f32 = 10.;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];
    };
}
// Lucide's drawings (ISC, `assets/icons/LICENSE`), the set the old shell used, and Pado's mark.
icons!(
    "pado", "files", "sparkles", "layout-dashboard", "waypoints", "git-compare-arrows", "plug", "settings", "folder-open", "folder",
    "chevron-right", "chevron-down", "x", "minus", "square", "copy", "plus", "arrow-up", "search", "panel-left", "panel-right",
    "refresh-cw", "circle-stop", "check", "terminal", "bookmark",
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

/// A panel: the rounded, bordered surface everything sits on, over the window's own colour.
pub fn panel() -> Div {
    let p = pal();
    div().flex().flex_col().min_w(px(0.)).bg(c(p.panel)).border_1().border_color(c(p.line)).rounded(px(RADIUS)).overflow_hidden()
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
        .rounded(px(8.))
        .bg(c(p.accent))
        .text_color(c(p.accent_fg))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| s.bg(c(p.accent_hover)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}
/// Something else that can be pressed: an outline.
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
        .rounded(px(8.))
        .border_1()
        .border_color(c(p.line_strong))
        .text_color(c(p.fg2))
        .text_size(px(12.5))
        .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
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
        .rounded(px(7.))
        .hover(move |s| s.bg(c(p.hover)))
        .cursor(CursorStyle::PointingHand)
        .child(icon(name, size, if on { p.fg } else { p.fg3 }).group_hover("icon-button", move |s| s.text_color(c(p.fg))))
}
/// A few choices side by side, one of them in force.
pub fn segmented() -> Div {
    let p = pal();
    div().flex().flex_none().p(px(3.)).rounded(px(9.)).bg(c(p.window)).border_1().border_color(c(p.line))
}
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .h(px(26.))
        .px(px(11.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(if on { p.fg } else { p.fg3 }))
        .when(on, |v| v.bg(c(p.raised)))
        .when(!on, |v| v.hover(move |s| s.text_color(c(p.fg2))))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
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
/// Pado at work: a wave rolling by with the seal riding on it. The mark's own two colours, so it
/// reads as Pado doing something rather than as a spinner.
///
/// It is drawn from the clock, and the window's own tick redraws it about eight times a second
/// while an agent works. Redrawing on every frame of the display, as an animation would, cost
/// about a quarter of a processor core for a picture this small.
pub fn wave(width: f32, height: f32) -> Div {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    const TURN: u128 = 1800;
    let t = (START.get_or_init(std::time::Instant::now).elapsed().as_millis() % TURN) as f32 / TURN as f32;
    let p = pal();
    {
        let el = div().w(px(width)).h(px(height)).flex_none();
        el.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let seal = (height * 0.36).max(3.);
                    let swell = height * 0.2;
                    // The water sits low so the seal has room above it.
                    let middle = height - swell - 1.5;
                    let y_at = |x: f32| middle - swell * wave_height(x / width, t);
                    let mut line = PathBuilder::stroke(px((height / 9.).clamp(1.2, 2.)));
                    line.move_to(bounds.origin + point(px(0.), px(y_at(0.))));
                    let mut x = 1.;
                    while x <= width {
                        line.line_to(bounds.origin + point(px(x), px(y_at(x))));
                        x += 1.;
                    }
                    if let Ok(line) = line.build() {
                        window.paint_path(line, c(p.accent));
                    }
                    let at = width * 0.5;
                    let mut rider = fill(Bounds::new(bounds.origin + point(px(at - seal / 2.), px(y_at(at) - seal - 1.)), size(px(seal), px(seal))), c(SEAL));
                    rider.corner_radii = Corners::all(px(seal / 5.));
                    window.paint_quad(rider);
                },
            )
            .size_full(),
        )
    }
}

/// A key, as on a keyboard.
pub fn kbd(label: &'static str) -> Div {
    let p = pal();
    div().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(c(p.raised)).border_1().border_color(c(p.line_strong)).font(font(MONO)).text_size(px(11.)).text_color(c(p.fg2)).child(label)
}
/// A bordered block inside a panel: a board item, an agent, a notice.
pub fn card() -> Div {
    let p = pal();
    div().flex().flex_col().gap(px(6.)).min_w(px(0.)).px(px(12.)).py(px(10.)).rounded(px(RADIUS)).border_1().border_color(c(p.line)).bg(c(p.sunken))
}

/// What a button with no words does, shown when the pointer rests on it.
pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = pal();
        div().px(px(8.)).py(px(4.)).rounded(px(6.)).bg(c(p.raised)).border_1().border_color(c(p.line_strong)).font(font(UI)).text_size(px(12.)).text_color(c(p.fg)).child(self.0.clone())
    }
}
pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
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
