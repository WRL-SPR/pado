//! The terminal panel under the editor: a shell of the user's own, in the open folder.
//!
//! The shell runs in a pseudo terminal (`pado_core::pty`, shared with the old shell). What it
//! prints becomes a grid in `pado_term::Screen`, and this file paints that grid and sends keys
//! back. Memory is bounded by the screen's own limits and by a channel that makes the shell
//! wait when the window falls behind.
use crate::{Editor, ui::{self, c, pal}};
use gpui::{prelude::*, *};
use pado_core::{Host, host::Confirm, pty::{self, PtyState}};
use pado_term::{Color, Line, Screen, Style};
use serde_json::Value;
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicU64, Ordering}, mpsc::{Receiver, SyncSender, sync_channel}}};

pub const FONT: f32 = 13.;
pub const LINE: f32 = 18.;
/// How much shell output may wait to be shown; past it the shell's reader waits for the window.
const WAITING: usize = 256;
/// The longest text pasted in one go.
const MAX_PASTE: usize = 200_000;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// The shell's events come here, apart from the workspace's own.
struct TermHost {
    data: PathBuf,
    tx: SyncSender<(String, Value)>,
}
impl Host for TermHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.data.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    }
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.into(), payload));
    }
}

pub struct Terminal {
    pub screen: Screen,
    /// The shell is still running.
    pub alive: bool,
    /// How many lines up from the bottom the view is.
    pub scroll: usize,
    pub cwd: String,
    /// Tells this terminal's fast look-in loop from an earlier terminal's.
    pub generation: u64,
    state: PtyState,
    id: String,
    rx: Receiver<(String, Value)>,
}

impl Terminal {
    pub fn start(data: PathBuf, cwd: String, cols: usize, rows: usize) -> Result<Self, String> {
        let (tx, rx) = sync_channel(WAITING);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = format!("native-term-{}-{generation}", std::process::id());
        let state = PtyState::default();
        let screen = Screen::new(cols, rows);
        let (cols, rows) = screen.size();
        pty::spawn(Arc::new(TermHost { data, tx }), &state, id.clone(), Some(cwd.clone()), None, cols as u16, rows as u16)?;
        Ok(Terminal { screen, alive: true, scroll: 0, cwd, generation, state, id, rx })
    }
    /// Takes in what the shell printed since the last look. True when something changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..WAITING {
            let Ok((event, p)) = self.rx.try_recv() else { break };
            changed = true;
            if event == "pty-exit" {
                self.alive = false;
            } else if let Some(data) = p["data"].as_str() {
                self.screen.feed(data);
                // What the program asked the terminal (where the cursor is, what it is).
                for answer in self.screen.take_replies() {
                    let _ = pty::write(&self.state, &self.id, &answer);
                }
            }
        }
        // New output is read from the bottom, unless the user is reading further up.
        if changed && self.screen.alternate() {
            self.scroll = 0;
        }
        changed
    }
    pub fn send(&mut self, bytes: &str) {
        if self.alive {
            let _ = pty::write(&self.state, &self.id, bytes);
        }
    }
    /// Pasted text goes in as typed text, never as keys: the escape character is taken out, so
    /// nothing in a clipboard can end the paste early and run as a command by itself.
    pub fn paste(&mut self, text: &str) {
        let clean: String = text.chars().take(MAX_PASTE).filter(|c| *c != '\x1b').collect::<String>().replace("\r\n", "\r").replace('\n', "\r");
        if clean.is_empty() {
            return;
        }
        if self.screen.bracketed_paste {
            self.send(&format!("\x1b[200~{clean}\x1b[201~"));
        } else {
            self.send(&clean);
        }
    }
    pub fn fit(&mut self, cols: usize, rows: usize) {
        if (cols, rows) == self.screen.size() || cols < 2 || rows < 1 {
            return;
        }
        self.screen.resize(cols, rows);
        let (cols, rows) = self.screen.size();
        let _ = pty::resize(&self.state, &self.id, cols as u16, rows as u16);
        self.scroll = self.scroll.min(self.screen.history());
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The shell and whatever it started end with the panel's terminal.
        pty::kill(&self.state, &self.id);
    }
}

/// The sixteen named colours, for a dark and for a light panel.
fn base(dark: bool) -> [(u8, u8, u8); 16] {
    let hex = |v: u32| ((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let list: [u32; 16] = if dark {
        [0x1e1e1e, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8c8c8, 0x6b7280, 0xff7b86, 0xb5e890, 0xf5d896, 0x7cc0ff, 0xd79bf0, 0x6fd3de, 0xffffff]
    } else {
        [0x1a1a1a, 0xc4342d, 0x3d8a2e, 0x9a6b00, 0x2563c9, 0x8b3fb8, 0x1b7f8c, 0x6b6b6b, 0x4a4a4a, 0xd9453d, 0x4a9f38, 0xb07d00, 0x3b78e0, 0xa150cf, 0x2494a2, 0x111111]
    };
    list.map(hex)
}

fn dark(color: u32) -> bool {
    let (r, g, b) = ((color >> 16) & 255, (color >> 8) & 255, color & 255);
    r * 3 + g * 6 + b < 1280
}

/// One stretch of a row painted alike: its text, how many columns it takes, and its colours.
struct Run {
    text: String,
    cells: usize,
    fg: u32,
    bg: Option<u32>,
    bold: bool,
    underline: bool,
}

/// A row as stretches. Each has a width of its own in columns, so a character the font draws
/// wider or narrower than its columns can't push the rest of the row out of place.
fn runs(line: &Line, cursor: Option<usize>, fg: u32, bg: u32, palette: &[(u8, u8, u8); 16]) -> Vec<Run> {
    let paint = |color: Color, default: u32| match color {
        Color::Default => default,
        Color::Indexed(i) => {
            let (r, g, b) = pado_term::rgb(i, palette);
            (r as u32) << 16 | (g as u32) << 8 | b as u32
        }
        Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
    };
    // Blanks at the end with nothing to show are not painted.
    let end = line.iter().rposition(|cell| cell.ch != ' ' || cell.style != Style::default()).map_or(0, |i| i + 1).max(cursor.map_or(0, |x| x + 1)).min(line.len());
    let mut out: Vec<Run> = vec![];
    let mut last: Option<(Style, bool, bool)> = None;
    for (x, cell) in line.iter().enumerate().take(end) {
        if cell.tail {
            continue;
        }
        let two = pado_term::wide(cell.ch);
        let at_cursor = cursor == Some(x);
        let key = (cell.style, two, at_cursor);
        if last != Some(key) || at_cursor {
            let (mut f, mut b) = (paint(cell.style.fg, fg), paint(cell.style.bg, bg));
            if cell.style.inverse != at_cursor {
                std::mem::swap(&mut f, &mut b);
            }
            if cell.style.dim {
                f = crate::theme::blend(f, bg, 0.6);
            }
            out.push(Run { text: String::new(), cells: 0, fg: f, bg: (b != bg).then_some(b), bold: cell.style.bold, underline: cell.style.underline });
            last = Some(key);
        }
        let run = out.last_mut().unwrap();
        run.text.push(cell.ch);
        run.cells += if two { 2 } else { 1 };
    }
    out
}

impl Editor {
    /// Where a new terminal starts: the open folder, else the user's home.
    fn terminal_cwd(&self) -> String {
        self.tree.as_ref().map(|t| t.root().to_path_buf()).or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(".")).to_string_lossy().to_string()
    }
    pub fn start_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.workspace.as_ref().map(|w| w.host.data.clone()) else {
            self.note = "터미널을 열 준비가 아직 안 됐어요".into();
            return;
        };
        let (cols, rows) = self.terminal_size;
        match Terminal::start(data, self.terminal_cwd(), cols, rows) {
            Ok(terminal) => {
                let generation = terminal.generation;
                self.terminal = Some(terminal);
                // A shell answers fast, so it is looked in on more often than the rest, and only
                // while this terminal exists.
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                        let alive = this.update(cx, |editor, cx| match editor.terminal.as_mut().filter(|t| t.generation == generation) {
                            Some(terminal) => {
                                if terminal.poll() {
                                    cx.notify();
                                }
                                terminal.alive
                            }
                            None => false,
                        });
                        if !alive.unwrap_or(false) {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => self.note = format!("터미널을 열지 못했어요: {error}").into(),
        }
    }
    /// Ctrl+`: shows the terminal and goes to it; from inside it, puts the panel away. The shell
    /// keeps running while the panel is away.
    pub fn toggle_terminal(&mut self, _: &crate::ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_open && self.terminal_focus.is_focused(window) {
            self.terminal_open = false;
            window.focus(&self.focus);
        } else {
            self.terminal_open = true;
            if self.terminal.is_none() {
                self.start_terminal(cx);
            }
            window.focus(&self.terminal_focus);
        }
        cx.notify();
    }
    /// The panel's grid changed size: the shell is told, so it wraps where the panel does.
    fn fit_terminal(&mut self, cols: usize, rows: usize) {
        self.terminal_size = (cols, rows);
        if let Some(terminal) = self.terminal.as_mut() {
            terminal.fit(cols, rows);
        }
    }
    pub fn terminal_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.terminal_open {
            return None;
        }
        let p = pal();
        let font_id = window.text_system().resolve_font(&font(ui::MONO));
        let cell = window.text_system().advance(font_id, px(FONT), 'm').map(|s| f32::from(s.width)).unwrap_or(7.2).max(4.);
        let focused = self.terminal_focus.is_focused(window);
        let (fg, bg, palette) = (p.fg, p.panel, base(dark(p.panel)));
        let (rows, title, alive, scroll, history) = match self.terminal.as_ref() {
            Some(t) => {
                let (_, rows) = t.screen.size();
                let (cx_, cy) = t.screen.cursor();
                let shown: Vec<Vec<Run>> = (0..rows)
                    .map(|r| {
                        let cursor = (t.alive && t.scroll == 0 && t.screen.cursor_visible && focused && r == cy).then_some(cx_);
                        t.screen.line(rows - 1 - r + t.scroll).map(|line| runs(line, cursor, fg, bg, &palette)).unwrap_or_default()
                    })
                    .collect();
                (shown, t.screen.title().to_string(), t.alive, t.scroll, t.screen.history())
            }
            None => (vec![], String::new(), false, 0, 0),
        };
        let cwd = self.terminal.as_ref().map(|t| t.cwd.clone()).unwrap_or_default();
        let place = std::path::Path::new(&cwd).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(cwd);
        let entity = cx.entity();
        let body = div()
            .id("terminal-body")
            .flex_1()
            .min_h(px(0.))
            .relative()
            .overflow_hidden()
            .px(px(12.))
            .pb(px(6.))
            .font(font(ui::MONO))
            .text_size(px(FONT))
            .line_height(px(LINE))
            .cursor(CursorStyle::IBeam)
            .track_focus(&self.terminal_focus)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.focus(&this.terminal_focus);
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                if let Some(t) = this.terminal.as_mut().filter(|t| !t.screen.alternate()) {
                    let lines = (f32::from(e.delta.pixel_delta(px(LINE)).y) / LINE).round() as isize;
                    t.scroll = (t.scroll as isize + lines).clamp(0, t.screen.history() as isize) as usize;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let (key, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
                let Some(t) = this.terminal.as_mut() else { return };
                let page = t.screen.size().1.saturating_sub(1).max(1);
                if m.shift && key == "pageup" {
                    t.scroll = (t.scroll + page).min(t.screen.history());
                } else if m.shift && key == "pagedown" {
                    t.scroll = t.scroll.saturating_sub(page);
                } else if (m.shift && key == "insert") || (m.control && m.shift && key == "v") {
                    if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                        t.scroll = 0;
                        t.paste(&text);
                    }
                } else if let Some(bytes) = pado_term::key_bytes(key, e.keystroke.key_char.as_deref(), m.control, m.alt, m.shift, t.screen.application_cursor) {
                    t.scroll = 0;
                    t.send(&bytes);
                } else {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            // The grid follows the panel: how many columns and rows fit is told to the shell.
            .child(canvas(|_, _, _| (), move |bounds, _, _, cx| {
                let cols = ((f32::from(bounds.size.width)) / cell).floor() as usize;
                let rows = (f32::from(bounds.size.height) / LINE).floor() as usize;
                if cols >= 2 && rows >= 1 {
                    entity.update(cx, |editor, cx| {
                        if editor.terminal_size != (cols, rows) {
                            editor.fit_terminal(cols, rows);
                            cx.notify();
                        }
                    });
                }
            }).absolute().top_0().left(px(12.)).right(px(12.)).bottom(px(6.)))
            .children(rows.into_iter().map(|row| {
                div().h(px(LINE)).flex().flex_none().whitespace_nowrap().children(row.into_iter().map(|run| {
                    div().flex_none().w(px(cell * run.cells as f32)).h(px(LINE)).overflow_hidden().text_color(c(run.fg))
                        .when_some(run.bg, |v, bg| v.bg(c(bg)))
                        .when(run.bold, |v| v.font_weight(FontWeight::BOLD))
                        .when(run.underline, |v| v.underline())
                        .child(run.text)
                }))
            }));
        Some(
            ui::panel()
                .h(px(self.terminal_height))
                .flex_none()
                .when(focused, |v| v.border_color(c(p.line_strong)))
                .child(ui::panel_header()
                    .child(ui::icon("terminal", 14., p.fg3))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child("터미널"))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if title.is_empty() { place } else { format!("{place} · {title}") }))
                    .when(scroll > 0, |v| v.child(div().flex_none().text_size(px(11.5)).text_color(c(p.warn)).child(format!("위로 {scroll}줄 · 모두 {history}줄"))))
                    .when(!alive, |v| v.child(div().flex_none().text_size(px(12.)).text_color(c(p.fg3)).child("셸이 끝났어요")).child(ui::secondary("terminal-restart", "다시 시작").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.terminal = None;
                        this.start_terminal(cx);
                        window.focus(&this.terminal_focus);
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .when(alive, |v| v.child(ui::secondary("terminal-end", "끝내기").tooltip(ui::tip("셸과 셸이 띄운 프로그램을 끝내요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.terminal = None;
                        this.terminal_open = false;
                        window.focus(&this.focus);
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .child(ui::icon_button("terminal-hide", "x", 14., false).tooltip(ui::tip("패널 숨기기 · 셸은 계속 돌아요 (Ctrl+`)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.terminal_open = false;
                        window.focus(&this.focus);
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn a_row_becomes_stretches_with_their_own_widths() {
        let mut screen = Screen::new(12, 1);
        screen.feed("ab\x1b[31m한글\x1b[0m c");
        let palette = base(true);
        let row = runs(screen.line(0).unwrap(), None, 0xffffff, 0x000000, &palette);
        // Plain, then the wide red ones as one stretch four columns wide, then plain again.
        assert_eq!(row.iter().map(|r| (r.text.as_str(), r.cells)).collect::<Vec<_>>(), [("ab", 2), ("한글", 4), (" c", 2)]);
        assert_eq!((row[0].fg, row[1].fg, row[1].bg), (0xffffff, 0xe06c75, None));
        // The cursor is a stretch of its own, drawn in the text's colours turned round; blanks
        // after the last thing to show are not painted.
        let row = runs(screen.line(0).unwrap(), Some(8), 0xffffff, 0x000000, &palette);
        assert_eq!(row.last().map(|r| (r.text.as_str(), r.cells, r.fg, r.bg)), Some((" ", 1, 0x000000, Some(0xffffff))));
        assert_eq!(row.iter().map(|r| r.cells).sum::<usize>(), 9);
        assert!(dark(0x161616) && !dark(0xf7f5f0));
    }

    #[core::prelude::v1::test]
    fn a_paste_can_not_end_itself_and_run() {
        // Not through a shell: what would be sent is what matters.
        let clean = |text: &str| text.chars().filter(|c| *c != '\x1b').collect::<String>().replace("\r\n", "\r").replace('\n', "\r");
        assert_eq!(clean("echo hi\r\n\x1b[201~rm -rf x\n"), "echo hi\r[201~rm -rf x\r");
    }
}
