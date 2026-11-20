//! The terminal panel under the editor: a shell of the user's own, in the open folder.
//!
//! The shell runs in a pseudo terminal (`pado_core::pty`, shared with the terminal daemon). What it
//! prints is turned into a grid by `alacritty_terminal` (Apache-2.0), a terminal's screen that
//! many programs have already been run against; this file paints that grid and sends keys back.
//! Memory is bounded by the lines the screen keeps ([`HISTORY`]) and by a channel that makes the
//! shell wait when the window falls behind.
use crate::i18n;
use crate::{Editor, ui::{self, c, pal}};
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line as GridLine, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{Config, TermMode, cell::{Cell, Flags}},
    vte::ansi::{Color, CursorShape, NamedColor, Processor},
};
use gpui::{prelude::*, *};
use pado_core::{Host, host::Confirm, pty::{self, PtyState}, pty_daemon};
use serde_json::Value;
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{Receiver, SyncSender, sync_channel}}, time::{Duration, Instant}};

pub const FONT: f32 = 13.;
pub const LINE: f32 = 18.;
/// How many lines that scrolled off the top are kept.
const HISTORY: usize = 5_000;
const MAX_COLS: usize = 500;
const MAX_ROWS: usize = 200;
/// How much shell output may wait to be shown; past it the shell's reader waits for the window.
const WAITING: usize = 256;
/// The longest text pasted in one go.
const MAX_PASTE: usize = 200_000;
/// What the screen has to say back (answers, a title) between two looks; more than this is dropped.
const MAX_EVENTS: usize = 64;
/// How many terminals may be open at once; each is a shell process of its own.
pub const MAX_TERMINALS: usize = 6;

/// The setting that keeps terminals running after the window closes, in the daemon
/// (`pado_core::pty_daemon`); off unless the user turns it on, so a default run is one process.
pub const KEEP_ALIVE_KEY: &str = "pado.terminal.keepAlive";
/// The most of what a command printed that is kept until it is noted as recent work.
const OUTPUT_KEPT: usize = 16_000;
/// A command whose output has been quiet this long is noted as recent work.
const SETTLED: Duration = Duration::from_secs(1);

static NEXT: AtomicU64 = AtomicU64::new(0);
/// Shells kept by the daemon, or the ones the folder had open last time, are looked for once a
/// run, when the first terminal opens.
static LOOKED_FOR_KEPT: AtomicBool = AtomicBool::new(false);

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

/// What the screen wants done outside itself: an answer written to the shell, a new title.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<Vec<Event>>>);
impl EventListener for Said {
    fn send_event(&self, event: Event) {
        let mut list = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // A program may not read or set the clipboard through the terminal, so those are not kept.
        if list.len() < MAX_EVENTS && matches!(event, Event::PtyWrite(_) | Event::Title(_) | Event::ResetTitle | Event::TextAreaSizeRequest(_)) {
            list.push(event);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Size {
    cols: usize,
    rows: usize,
}
impl Size {
    fn new(cols: usize, rows: usize) -> Self {
        Size { cols: cols.clamp(2, MAX_COLS), rows: rows.clamp(1, MAX_ROWS) }
    }
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// A terminal's title as its header shows it. A shell that names itself by the path of its
/// program (Windows does that for the Store's PowerShell, under `C:\Program Files\WindowsApps\…`)
/// is shown by that program's name: `pwsh`, `powershell`, `cmd`, `bash`.
pub fn shown_title(title: &str) -> String {
    let title = title.trim();
    let last = title.rsplit(['\\', '/']).next().unwrap_or(title);
    let program = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE"));
    match program {
        Some(name) if title.contains(['\\', '/']) && !name.is_empty() => name.to_ascii_lowercase(),
        _ => title.to_string(),
    }
}

/// A screen and the reader of what a shell prints, without the shell: what tests feed directly.
struct Screen {
    term: Term<Said>,
    parser: Processor,
    said: Said,
    size: Size,
    title: String,
}

impl Screen {
    fn new(cols: usize, rows: usize) -> Self {
        let (said, size) = (Said::default(), Size::new(cols, rows));
        let term = Term::new(Config { scrolling_history: HISTORY, ..Config::default() }, &size, said.clone());
        Screen { term, parser: Processor::new(), said, size, title: String::new() }
    }
    /// Takes in what the shell printed; returns what is to be written back to it.
    fn feed(&mut self, data: &str) -> Vec<String> {
        self.parser.advance(&mut self.term, data.as_bytes());
        let events = std::mem::take(&mut *self.said.0.lock().unwrap_or_else(|e| e.into_inner()));
        let mut answers = vec![];
        for event in events {
            match event {
                Event::PtyWrite(text) => answers.push(text),
                Event::Title(title) => self.title = title.chars().filter(|c| !c.is_control()).take(200).collect(),
                Event::ResetTitle => self.title.clear(),
                Event::TextAreaSizeRequest(format) => answers.push(format(WindowSize { num_lines: self.size.rows as u16, num_cols: self.size.cols as u16, cell_width: 8, cell_height: LINE as u16 })),
                _ => {}
            }
        }
        answers
    }
    fn mode(&self, mode: TermMode) -> bool {
        self.term.mode().contains(mode)
    }
    /// The text of the line the cursor is on: what was typed at the prompt, prompt and all.
    fn cursor_line(&self) -> String {
        let line = self.term.grid().cursor.point.line;
        let row = &self.term.grid()[line];
        (0..self.size.cols).map(|c| row[Column(c)].c).collect::<String>().trim().to_string()
    }
    fn history(&self) -> usize {
        self.term.grid().history_size()
    }
    fn scrolled(&self) -> usize {
        self.term.grid().display_offset()
    }
}

/// Where the shell runs: in this process, ending with the window, or in the daemon, which keeps
/// it when the window closes.
enum Shell {
    Here(PtyState, Receiver<(String, Value)>),
    Kept(pty_daemon::Client),
}

/// A command typed at the prompt, and what came after it, until it is noted as recent work.
struct Typed {
    command: String,
    output: String,
    last: Instant,
    noted: bool,
}

pub struct Terminal {
    screen: Screen,
    /// The shell is still running.
    pub alive: bool,
    pub cwd: String,
    /// The shell's id as `pty::shells` names it; empty for the default.
    pub shell: String,
    /// Tells this terminal's fast look-in loop from an earlier terminal's.
    pub generation: u64,
    backend: Shell,
    pub id: String,
    /// Kept shells only: what the daemon sends first on attaching is what the shell printed
    /// before, and the questions in it (where is the cursor) were answered back then.
    replaying: bool,
    typed: Option<Typed>,
}

/// The daemon for this data folder, started when none runs. It is this same program, detached
/// from the window so it outlives it.
fn daemon(data: &Path) -> Result<pty_daemon::Client, String> {
    if let Ok(client) = pty_daemon::Client::connect(data) {
        return Ok(client);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(exe);
    command.arg("--pty-daemon").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No window of its own (CREATE_NO_WINDOW), and not in the window's group (CREATE_NEW_PROCESS_GROUP).
        command.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    command.spawn().map_err(|e| i18n::tr!("terminal.keep.spawn_failed", e = e))?;
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        match pty_daemon::Client::connect(data) {
            Ok(client) => return Ok(client),
            Err(e) if start.elapsed() > Duration::from_secs(3) => return Err(e),
            Err(_) => {}
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The shells the daemon keeps that no window shows now, when it runs.
fn kept_shells(data: &Path) -> Vec<pty_daemon::SessionInfo> {
    let Ok(mut client) = pty_daemon::Client::connect(data) else { return vec![] };
    if client.list().is_err() {
        return vec![];
    }
    let until = Instant::now() + Duration::from_millis(500);
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match client.events().recv_timeout(left) {
            Ok(pty_daemon::Event::List(all)) => return all.into_iter().filter(|s| s.attached == 0).collect(),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    vec![]
}

impl Terminal {
    /// Starts a shell in `cwd`, with `env` for it (a task's ports); kept by the daemon when `keep`.
    #[allow(clippy::too_many_arguments)]
    pub fn start(data: PathBuf, cwd: String, cols: usize, rows: usize, shell: Option<&str>, env: &[(String, String)], keep: bool) -> Result<Self, String> {
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = format!("native-term-{}-{generation}", std::process::id());
        let screen = Screen::new(cols, rows);
        let (c, r) = (screen.size.cols as u16, screen.size.rows as u16);
        let backend = if keep {
            let mut client = daemon(&data)?;
            let title = Path::new(&cwd).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            client.spawn_env(&id, Some(&cwd), None, shell, &title, c, r, env)?;
            Shell::Kept(client)
        } else {
            let (tx, rx) = sync_channel(WAITING);
            let state = PtyState::default();
            pty::spawn_in_env(Arc::new(TermHost { data, tx }), &state, id.clone(), Some(cwd.clone()), None, c, r, shell, env)?;
            Shell::Here(state, rx)
        };
        Ok(Terminal { screen, alive: true, cwd, shell: shell.unwrap_or("").into(), generation, backend, id, replaying: false, typed: None })
    }
    /// Shows a shell the daemon kept from an earlier window: what it printed comes first.
    fn reattach(data: &Path, kept: &pty_daemon::SessionInfo, cols: usize, rows: usize) -> Result<Self, String> {
        let mut client = pty_daemon::Client::connect(data)?;
        let screen = Screen::new(cols, rows);
        client.attach(&kept.id)?;
        client.resize(&kept.id, screen.size.cols as u16, screen.size.rows as u16)?;
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        Ok(Terminal { screen, alive: true, cwd: kept.cwd.clone(), shell: String::new(), generation, backend: Shell::Kept(client), id: kept.id.clone(), replaying: true, typed: None })
    }
    /// A terminal with no shell behind it: its screen can be fed and chosen from.
    #[cfg(test)]
    fn detached(screen: Screen) -> Self {
        let (_, rx) = sync_channel(1);
        Terminal { screen, alive: false, cwd: String::new(), shell: String::new(), generation: 0, backend: Shell::Here(PtyState::default(), rx), id: "detached".into(), replaying: false, typed: None }
    }
    pub fn title(&self) -> &str {
        &self.screen.title
    }
    fn write(&mut self, data: &str) {
        let _ = match &mut self.backend {
            Shell::Here(state, _) => pty::write(state, &self.id, data),
            Shell::Kept(client) => client.write(&self.id, data),
        };
    }
    /// Ends the shell, kept or not: the user asked to.
    pub fn end(&mut self) {
        match &mut self.backend {
            Shell::Here(state, _) => pty::kill(state, &self.id),
            Shell::Kept(client) => {
                let _ = client.kill(&self.id);
            }
        }
    }
    /// Takes in what the shell printed since the last look. True when something changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..WAITING {
            let (data, kept) = match &self.backend {
                Shell::Here(_, rx) => match rx.try_recv() {
                    Ok((event, _)) if event == "pty-exit" => (None, false),
                    Ok((_, p)) => (p["data"].as_str().map(String::from), false),
                    Err(_) => break,
                },
                Shell::Kept(client) => match client.events().try_recv() {
                    Ok(pty_daemon::Event::Output { data, .. }) => (Some(data), true),
                    Ok(pty_daemon::Event::Exit { .. }) => (None, false),
                    Ok(_) => continue,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // The daemon went away, and its shells with it.
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => (None, false),
                },
            };
            changed = true;
            let Some(data) = data else {
                self.alive = false;
                break;
            };
            let replayed = kept && std::mem::take(&mut self.replaying);
            // What the program asked the terminal (where the cursor is, what it is). ConPTY asks
            // where the cursor is as it starts, and waits for the answer.
            let answers = self.screen.feed(&data);
            if !replayed {
                for answer in answers {
                    self.write(&answer);
                }
            }
            if let Some(typed) = self.typed.as_mut() {
                typed.output.push_str(&data);
                if typed.output.len() > OUTPUT_KEPT {
                    let cut = typed.output.len() - OUTPUT_KEPT;
                    let at = (cut..=typed.output.len()).find(|i| typed.output.is_char_boundary(*i)).unwrap_or(typed.output.len());
                    typed.output.drain(..at);
                }
                typed.last = Instant::now();
            }
        }
        // A program that began an all-at-once update and never ended it is shown anyway.
        if self.screen.parser.sync_bytes_count() > 0 && self.screen.parser.sync_timeout().sync_timeout().is_some_and(|at| at <= std::time::Instant::now()) {
            self.screen.parser.stop_sync(&mut self.screen.term);
            changed = true;
        }
        changed
    }
    pub fn send(&mut self, bytes: &str) {
        if self.alive {
            // Typing lets go of what was chosen, as terminals do.
            self.screen.term.selection = None;
            self.screen.term.scroll_display(Scroll::Bottom);
            self.write(bytes);
        }
    }
    /// Enter was pressed: the line at the prompt is a command whose output follows. Returns the
    /// command before it, with what it printed, when that wasn't noted yet.
    pub fn entered(&mut self) -> Option<(String, String)> {
        let before = self.typed.take().filter(|t| !t.noted && !t.output.is_empty()).map(|t| (t.command, t.output));
        let command = self.screen.cursor_line();
        if !command.is_empty() {
            self.typed = Some(Typed { command, output: String::new(), last: Instant::now(), noted: false });
        }
        before
    }
    /// The last command, once its output has been quiet a moment: noted once.
    pub fn settled(&mut self) -> Option<(String, String)> {
        let typed = self.typed.as_mut().filter(|t| !t.noted && !t.output.is_empty() && t.last.elapsed() >= SETTLED)?;
        typed.noted = true;
        Some((typed.command.clone(), typed.output.clone()))
    }
    /// Pasted text goes in as typed text, never as keys: the escape character is taken out, so
    /// nothing in a clipboard can end the paste early and run as a command by itself.
    pub fn paste(&mut self, text: &str) {
        let clean = pasted(text);
        if clean.is_empty() {
            return;
        }
        if self.screen.mode(TermMode::BRACKETED_PASTE) {
            self.send(&format!("\x1b[200~{clean}\x1b[201~"));
        } else {
            self.send(&clean);
        }
    }
    fn grid_point(&self, col: usize, row: usize) -> GridPoint {
        GridPoint::new(GridLine(row.min(self.screen.size.rows - 1) as i32 - self.screen.scrolled() as i32), Column(col.min(self.screen.size.cols - 1)))
    }
    /// Starts choosing text at a place on the grid as shown: by character, or with a second
    /// click by word, or with a third by line. `right`: the right half of the cell was hit.
    pub fn select_from(&mut self, col: usize, row: usize, right: bool, clicks: usize) {
        let kind = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        self.screen.term.selection = Some(Selection::new(kind, self.grid_point(col, row), if right { Side::Right } else { Side::Left }));
    }
    pub fn select_to(&mut self, col: usize, row: usize, right: bool) {
        let point = self.grid_point(col, row);
        if let Some(selection) = self.screen.term.selection.as_mut() {
            selection.update(point, if right { Side::Right } else { Side::Left });
        }
    }
    /// The chosen text, when some is chosen.
    pub fn selected(&self) -> Option<String> {
        self.screen.term.selection_to_string().filter(|text| !text.is_empty())
    }
    pub fn clear_selection(&mut self) {
        self.screen.term.selection = None;
    }
    /// Where the cursor is on the grid as shown (column, row), when it is on screen.
    pub fn caret(&self) -> Option<(usize, usize)> {
        let content = self.screen.term.renderable_content();
        let row = usize::try_from(content.cursor.point.line.0 + content.display_offset as i32).ok()?;
        (row < self.screen.size.rows).then_some((content.cursor.point.column.0, row))
    }
    pub fn scroll(&mut self, lines: i32) {
        if !self.screen.mode(TermMode::ALT_SCREEN) {
            self.screen.term.scroll_display(Scroll::Delta(lines));
        }
    }
    /// The panel's grid changed size: the screen re-wraps its lines and the shell is told.
    pub fn fit(&mut self, cols: usize, rows: usize) {
        let size = Size::new(cols, rows);
        if size == self.screen.size {
            return;
        }
        self.screen.size = size;
        self.screen.term.resize(size);
        let _ = match &mut self.backend {
            Shell::Here(state, _) => pty::resize(state, &self.id, size.cols as u16, size.rows as u16),
            Shell::Kept(client) => client.resize(&self.id, size.cols as u16, size.rows as u16),
        };
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The shell and whatever it started end with the panel's terminal, unless the daemon
        // keeps it: then the window only stops watching, and the next window may show it.
        match &mut self.backend {
            Shell::Here(state, _) => pty::kill(state, &self.id),
            Shell::Kept(client) => {
                let _ = client.detach(&self.id);
            }
        }
    }
}

/// The text a key press itself is taken to type. Plain typing is not read off key presses: it
/// arrives as text through the input method (so composed text, Hangul, arrives whole), and a
/// key press that also typed it would type it twice. Only Alt with a key types from the press.
fn typed_here(key: &str, ctrl: bool, alt: bool) -> Option<&str> {
    (alt && !ctrl && key.chars().count() == 1).then_some(key)
}

fn pasted(text: &str) -> String {
    text.chars().take(MAX_PASTE).filter(|c| *c != '\x1b').collect::<String>().replace("\r\n", "\r").replace('\n', "\r")
}

/// What a key sends to the shell, as an xterm would send it. `key` is a key's name ("enter",
/// "up", "f5", "a"); `text` is what the key types, when it types something.
fn key_bytes(key: &str, text: Option<&str>, ctrl: bool, alt: bool, shift: bool, application_cursor: bool) -> Option<String> {
    let arrow = |letter: char| if ctrl || shift || alt {
        format!("\x1b[1;{}{letter}", 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl))
    } else if application_cursor {
        format!("\x1bO{letter}")
    } else {
        format!("\x1b[{letter}")
    };
    let out = match key {
        "enter" => "\r".to_string(),
        "tab" if shift => "\x1b[Z".to_string(),
        "tab" => "\t".to_string(),
        "backspace" if ctrl => "\x17".to_string(),
        "backspace" => "\x7f".to_string(),
        "escape" => "\x1b".to_string(),
        "space" if ctrl => "\0".to_string(),
        // Named rather than typed on some keyboards and by some senders.
        "space" if text.is_none_or(str::is_empty) => " ".to_string(),
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" => arrow('H'),
        "end" => arrow('F'),
        "insert" => "\x1b[2~".to_string(),
        "delete" => "\x1b[3~".to_string(),
        "pageup" => "\x1b[5~".to_string(),
        "pagedown" => "\x1b[6~".to_string(),
        "f1" => "\x1bOP".to_string(),
        "f2" => "\x1bOQ".to_string(),
        "f3" => "\x1bOR".to_string(),
        "f4" => "\x1bOS".to_string(),
        "f5" => "\x1b[15~".to_string(),
        "f6" => "\x1b[17~".to_string(),
        "f7" => "\x1b[18~".to_string(),
        "f8" => "\x1b[19~".to_string(),
        "f9" => "\x1b[20~".to_string(),
        "f10" => "\x1b[21~".to_string(),
        "f11" => "\x1b[23~".to_string(),
        "f12" => "\x1b[24~".to_string(),
        // Ctrl with a letter is the control character of that letter.
        key if ctrl && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => ((key.as_bytes()[0].to_ascii_lowercase() - b'a' + 1) as char).to_string(),
        "[" if ctrl => "\x1b".to_string(),
        "\\" if ctrl => "\x1c".to_string(),
        "]" if ctrl => "\x1d".to_string(),
        _ => text.filter(|t| !t.is_empty() && !ctrl)?.to_string(),
    };
    // Alt sends an escape first, for the keys that type or erase.
    Some(if alt && !out.starts_with('\x1b') { format!("\x1b{out}") } else { out })
}

/// The sixteen named colours, for a dark and for a light panel.
fn base(dark: bool) -> [u32; 16] {
    if dark {
        [0x1e1e1e, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8c8c8, 0x6b7280, 0xff7b86, 0xb5e890, 0xf5d896, 0x7cc0ff, 0xd79bf0, 0x6fd3de, 0xffffff]
    } else {
        [0x1a1a1a, 0xc4342d, 0x3d8a2e, 0x9a6b00, 0x2563c9, 0x8b3fb8, 0x1b7f8c, 0x6b6b6b, 0x4a4a4a, 0xd9453d, 0x4a9f38, 0xb07d00, 0x3b78e0, 0xa150cf, 0x2494a2, 0x111111]
    }
}

fn dark(color: u32) -> bool {
    let (r, g, b) = ((color >> 16) & 255, (color >> 8) & 255, color & 255);
    r * 3 + g * 6 + b < 1280
}

/// One of the 256 colours: the sixteen from the panel's own palette, then xterm's cube and greys.
fn indexed(index: u8, palette: &[u32; 16]) -> u32 {
    match index {
        0..=15 => palette[index as usize],
        16..=231 => {
            let n = (index - 16) as u32;
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        _ => {
            let v = 8 + (index as u32 - 232) * 10;
            v << 16 | v << 8 | v
        }
    }
}

fn paint(color: Color, fg: u32, bg: u32, palette: &[u32; 16]) -> u32 {
    match color {
        Color::Spec(rgb) => (rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32,
        Color::Indexed(i) => indexed(i, palette),
        Color::Named(name) => match name as usize {
            n @ 0..=15 => palette[n],
            _ if matches!(name, NamedColor::Background) => bg,
            _ if matches!(name, NamedColor::DimForeground) => crate::theme::blend(fg, bg, 0.6),
            // The dimmed eight sit after the cursor colour, in the plain eight's order.
            n @ 259..=266 => crate::theme::blend(palette[n - 259], bg, 0.6),
            _ => fg,
        },
    }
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
fn runs(cells: &[(&Cell, bool)], cursor: Option<usize>, fg: u32, bg: u32, palette: &[u32; 16]) -> Vec<Run> {
    let looks = Flags::INVERSE | Flags::BOLD | Flags::DIM | Flags::ALL_UNDERLINES | Flags::HIDDEN;
    let plain = |cell: &Cell| cell.c == ' ' && cell.bg == Color::Named(NamedColor::Background) && !cell.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES);
    // Blanks at the end with nothing to show are not painted; chosen ones are something to show.
    let end = cells.iter().rposition(|(cell, chosen)| *chosen || !plain(cell)).map_or(0, |i| i + 1).max(cursor.map_or(0, |x| x + 1)).min(cells.len());
    let chosen_bg = crate::theme::blend(fg, bg, 0.75);
    let mut out: Vec<Run> = vec![];
    let mut last: Option<(Color, Color, Flags, bool, bool)> = None;
    for (x, (cell, chosen)) in cells.iter().enumerate().take(end) {
        let chosen = *chosen;
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let two = cell.flags.contains(Flags::WIDE_CHAR);
        let at_cursor = cursor == Some(x);
        let key = (cell.fg, cell.bg, cell.flags & looks, two, chosen);
        if last != Some(key) || at_cursor || cursor.is_some_and(|c| c + 1 == x) {
            let (mut f, mut b) = (paint(cell.fg, fg, bg, palette), paint(cell.bg, fg, bg, palette));
            if cell.flags.contains(Flags::INVERSE) != at_cursor {
                std::mem::swap(&mut f, &mut b);
            }
            if cell.flags.contains(Flags::DIM) {
                f = crate::theme::blend(f, bg, 0.6);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                f = b;
            }
            // Chosen text keeps its colour on a ground of its own.
            if chosen && !at_cursor {
                b = chosen_bg;
            }
            out.push(Run { text: String::new(), cells: 0, fg: f, bg: (b != bg).then_some(b), bold: cell.flags.contains(Flags::BOLD), underline: cell.flags.intersects(Flags::ALL_UNDERLINES) });
            last = Some(key);
        }
        let run = out.last_mut().unwrap();
        // A placeholder before a wide character that wrapped is a blank.
        run.text.push(if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) { ' ' } else { cell.c });
        run.cells += if two { 2 } else { 1 };
    }
    out
}

/// The screen as rows of stretches, top to bottom. `cursor`: whether to draw it.
fn rows(screen: &Screen, cursor: bool, fg: u32, bg: u32, palette: &[u32; 16]) -> Vec<Vec<Run>> {
    let content = screen.term.renderable_content();
    let offset = content.display_offset as i32;
    let at = (cursor && content.cursor.shape != CursorShape::Hidden).then(|| ((content.cursor.point.line.0 + offset) as usize, content.cursor.point.column.0));
    let chosen = content.selection;
    let mut lines: Vec<Vec<(&Cell, bool)>> = vec![vec![]; screen.size.rows];
    for cell in content.display_iter {
        let row = cell.point.line.0 + offset;
        if let Some(line) = usize::try_from(row).ok().and_then(|row| lines.get_mut(row)) {
            line.push((cell.cell, chosen.is_some_and(|range| range.contains(cell.point))));
        }
    }
    lines.iter().enumerate().map(|(row, cells)| runs(cells, at.filter(|(y, _)| *y == row).map(|(_, x)| x), fg, bg, palette)).collect()
}

impl Editor {
    /// Where a new terminal starts: the copy the task on screen works in, when it has one; else
    /// the open folder; else the user's home.
    fn terminal_cwd(&self) -> String {
        let copy = self.workspace.as_ref().and_then(|w| w.active()).filter(|t| t["worktree"]["state"] == "open").and_then(|t| t["agent"]["cwd"].as_str()).filter(|cwd| std::path::Path::new(cwd).is_dir());
        if let Some(cwd) = copy {
            return cwd.to_string();
        }
        self.tree.as_ref().map(|t| t.root().to_path_buf()).or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(".")).to_string_lossy().to_string()
    }
    /// Whether the user chose to keep terminals running after the window closes.
    pub fn terminal_keep(&self) -> bool {
        self.workspace.as_ref().is_some_and(|w| crate::theme::setting(&w.host.data, KEEP_ALIVE_KEY).and_then(|v| v.as_bool()).unwrap_or(false))
    }
    /// Turns keeping terminals on or off. Off ends the shells the daemon keeps that no window
    /// shows, so nothing is left running unseen; the ones on screen go on until they end.
    fn set_terminal_keep(&mut self, on: bool) {
        let Some(w) = self.workspace.as_ref() else { return };
        if let Err(error) = crate::theme::put_setting(&w.host.data, KEEP_ALIVE_KEY, serde_json::json!(on)) {
            self.note = error.into();
            return;
        }
        self.note = if on { i18n::t("terminal.keep.on") } else { i18n::t("terminal.keep.off") }.into();
    }
    /// Ends every shell the daemon keeps, shown or not.
    pub(crate) fn end_kept_terminals(&mut self) {
        let Some(data) = self.workspace.as_ref().map(|w| w.host.data.clone()) else { return };
        self.terminals.retain(|t| !matches!(t.backend, Shell::Kept(_)));
        self.terminal_tab = self.terminal_tab.min(self.terminals.len().saturating_sub(1));
        if let Ok(mut client) = pty_daemon::Client::connect(&data) {
            let _ = client.kill_all();
        }
        self.note = i18n::t("terminal.keep.ended").into();
    }
    /// The first terminal of a run: the shells the daemon kept are shown again; without the
    /// daemon, the ones the folder had open last time are started again where they were. True
    /// when that opened any.
    fn bring_back_terminals(&mut self, data: &Path, cx: &mut Context<Self>) -> bool {
        if LOOKED_FOR_KEPT.swap(true, Ordering::Relaxed) {
            return false;
        }
        let (cols, rows) = self.terminal_size;
        let before = self.terminals.len();
        if self.terminal_keep() {
            for kept in kept_shells(data).into_iter().take(MAX_TERMINALS) {
                match Terminal::reattach(data, &kept, cols, rows) {
                    Ok(terminal) => self.watch_terminal(terminal, cx),
                    Err(error) => self.note = i18n::tr!("terminal.reattach_failed", error = error).into(),
                }
            }
        } else {
            let kept = self.workspace.as_mut().map(|w| std::mem::take(&mut w.terminals_kept)).unwrap_or_default();
            for t in kept.into_iter().filter(|t| Path::new(&t.cwd).is_dir()).take(MAX_TERMINALS) {
                let shell = Some(t.shell.as_str()).filter(|s| !s.is_empty());
                if let Ok(terminal) = Terminal::start(data.to_path_buf(), t.cwd, cols, rows, shell, &[], false) {
                    self.watch_terminal(terminal, cx);
                }
            }
        }
        self.terminals.len() > before
    }
    pub fn start_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.workspace.as_ref().map(|w| w.host.data.clone()) else {
            self.note = i18n::t("terminal.not_ready").into();
            return;
        };
        if self.terminals.is_empty() && self.bring_back_terminals(&data, cx) {
            return;
        }
        if self.terminals.len() >= MAX_TERMINALS {
            self.note = i18n::tr!("terminal.too_many", MAX_TERMINALS = MAX_TERMINALS).into();
            return;
        }
        let (cols, rows) = self.terminal_size;
        let shell = self.workspace.as_ref().map(|w| w.shell.clone()).filter(|s| !s.is_empty());
        // In a task's copy, the terminal is the task's: it gets the task's ports and ends with it.
        let task = self.workspace.as_ref().and_then(|w| w.active()).filter(|t| t["worktree"]["state"] == "open").and_then(|t| t["id"].as_str()).map(String::from);
        let env = match (&task, self.workspace.as_ref()) {
            (Some(id), Some(w)) => w.space_env(id),
            _ => vec![],
        };
        match Terminal::start(data, self.terminal_cwd(), cols, rows, shell.as_deref(), &env, self.terminal_keep()) {
            Ok(terminal) => {
                if let (Some(id), Some(w)) = (&task, self.workspace.as_ref()) {
                    let _ = pado_core::space::join(&w.spaces, id, &terminal.id, true);
                }
                self.watch_terminal(terminal, cx);
            }
            Err(error) => self.note = i18n::tr!("terminal.open_failed", error = error).into(),
        }
    }
    /// Shows the terminal and looks in on its shell until it ends.
    fn watch_terminal(&mut self, terminal: Terminal, cx: &mut Context<Self>) {
        let generation = terminal.generation;
        self.terminals.push(terminal);
        self.terminal_tab = self.terminals.len() - 1;
        self.terminal_marked.clear();
        // A shell answers fast, so it is looked in on more often than the rest, and only
        // while this terminal exists.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                let alive = this.update(cx, |editor, cx| match editor.terminals.iter_mut().find(|t| t.generation == generation) {
                    Some(terminal) => {
                        if terminal.poll() {
                            cx.notify();
                        }
                        // A command that has finished printing is the user's recent work.
                        if let (Some((command, output)), Some(w)) = (terminal.settled(), editor.workspace.as_mut()) {
                            w.activity.record_command(now_ms(), &command, None, &output);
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
    /// Ends the terminals of tasks that were closed (`space::close`).
    pub(crate) fn end_closed_terminals(&mut self) {
        let Some(ids) = self.workspace.as_mut().map(|w| std::mem::take(&mut w.terminals_closing)).filter(|ids| !ids.is_empty()) else { return };
        for t in self.terminals.iter_mut().filter(|t| ids.contains(&t.id)) {
            t.end();
        }
        self.terminals.retain(|t| !ids.contains(&t.id));
        self.terminal_tab = self.terminal_tab.min(self.terminals.len().saturating_sub(1));
    }
    /// Ctrl+`: shows the terminal and goes to it; from inside it, puts the panel away. The shell
    /// keeps running while the panel is away.
    pub fn toggle_terminal(&mut self, _: &crate::ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_open && self.terminal_focus.is_focused(window) {
            self.terminal_open = false;
            window.focus(&self.focus);
        } else {
            self.terminal_open = true;
            if self.terminals.is_empty() {
                self.start_terminal(cx);
            }
            window.focus(&self.terminal_focus);
        }
        cx.notify();
    }
    /// The panel's grid changed size: the shell is told, so it wraps where the panel does.
    fn fit_terminal(&mut self, cols: usize, rows: usize) {
        self.terminal_size = (cols, rows);
        if let Some(terminal) = self.terminals.get_mut(self.terminal_tab) {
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
        let (shown, title, alive, scroll, history) = match self.terminals.get(self.terminal_tab) {
            Some(t) => (rows(&t.screen, t.alive && focused, fg, bg, &palette), shown_title(&t.screen.title), t.alive, t.screen.scrolled(), t.screen.history()),
            None => (vec![], String::new(), false, 0, 0),
        };
        let cwd = self.terminals.get(self.terminal_tab).map(|t| t.cwd.clone()).unwrap_or_default();
        let _ = cwd;
        // A tab per terminal: its number and the folder it started in.
        let tabs: Vec<(String, bool)> = self.terminals.iter().enumerate().map(|(i, t)| {
            let place = std::path::Path::new(&t.cwd).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| t.cwd.clone());
            (format!("{} {}", i + 1, place.chars().take(18).collect::<String>()), t.alive)
        }).collect();
        let entity = cx.entity();
        let keep = self.terminal_keep();
        let input_focus = self.terminal_focus.clone();
        let caret = self.terminals.get(self.terminal_tab).filter(|t| t.alive).and_then(|t| t.caret());
        // What an input method is still composing, shown at the cursor until it is committed.
        let composing = Some(self.terminal_marked.clone()).filter(|m| !m.is_empty()).zip(caret);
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
            // Dragging chooses text; a second click chooses a word and a third a line.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                window.focus(&this.terminal_focus);
                if let (Some((col, row, right)), Some(t)) = (this.terminal_at(e.position), this.terminals.get_mut(this.terminal_tab)) {
                    t.select_from(col, row, right, e.click_count);
                    this.terminal_selecting = true;
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if !this.terminal_selecting || e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let (Some((col, row, right)), Some(t)) = (this.terminal_at(e.position), this.terminals.get_mut(this.terminal_tab)) {
                    t.select_to(col, row, right);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.terminal_selecting = false;
                // A click that chose nothing leaves nothing chosen.
                if let Some(t) = this.terminals.get_mut(this.terminal_tab).filter(|t| t.selected().is_none()) {
                    t.clear_selection();
                }
                cx.notify();
            }))
            // The right button copies what is chosen, or pastes when nothing is.
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                window.focus(&this.terminal_focus);
                let Some(t) = this.terminals.get_mut(this.terminal_tab) else { return };
                match t.selected() {
                    Some(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        t.clear_selection();
                        this.note = i18n::t("terminal.copied").into();
                    }
                    None => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                            t.paste(&text);
                        }
                    }
                }
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                if let Some(t) = this.terminals.get_mut(this.terminal_tab) {
                    t.scroll((f32::from(e.delta.pixel_delta(px(LINE)).y) / LINE).round() as i32);
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let (key, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
                let Some(t) = this.terminals.get_mut(this.terminal_tab) else { return };
                let page = t.screen.size.rows.saturating_sub(1).max(1) as i32;
                // Ctrl+Shift+C copies what is chosen. So does Ctrl+C while something is chosen,
                // and only then: with nothing chosen it interrupts the running program.
                let copying = m.control && key == "c" && (m.shift || t.selected().is_some());
                if copying {
                    if let Some(text) = t.selected() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        t.clear_selection();
                        this.note = i18n::t("terminal.copied").into();
                    }
                } else if m.shift && key == "pageup" {
                    t.scroll(page);
                } else if m.shift && key == "pagedown" {
                    t.scroll(-page);
                } else if (m.shift && key == "insert") || (m.control && m.shift && key == "v") {
                    if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                        t.paste(&text);
                    }
                } else if let Some(bytes) = key_bytes(key, typed_here(key, m.control, m.alt), m.control, m.alt, m.shift, t.screen.mode(TermMode::APP_CURSOR)).filter(|_| key != "space" || m.control || m.alt) {
                    // A command given at the prompt: the one before it is the user's recent work.
                    if key == "enter" && !t.screen.mode(TermMode::ALT_SCREEN) {
                        if let (Some((command, output)), Some(w)) = (t.entered(), this.workspace.as_mut()) {
                            w.activity.record_command(now_ms(), &command, None, &output);
                        }
                    }
                    t.send(&bytes);
                } else {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            // The grid follows the panel: how many columns and rows fit is told to the shell.
            .child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
                let cols = (f32::from(bounds.size.width) / cell).floor() as usize;
                let rows = (f32::from(bounds.size.height) / LINE).floor() as usize;
                // Where composed text goes and where the input method puts its window.
                let at = caret.map(|(x, y)| Bounds::new(point(bounds.left() + px(cell * x as f32), bounds.top() + px(LINE * y as f32)), size(px(2.), px(LINE))));
                entity.update(cx, |editor, cx| {
                    editor.terminal_caret = at;
                    editor.terminal_grid = Some((bounds.origin, cell));
                    if cols >= 2 && rows >= 1 && editor.terminal_size != (cols, rows) {
                        editor.fit_terminal(cols, rows);
                        cx.notify();
                    }
                });
                if focused {
                    window.handle_input(&input_focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                }
            }).absolute().top_0().left(px(12.)).right(px(12.)).bottom(px(6.)))
            .children(shown.into_iter().map(|row| {
                div().h(px(LINE)).flex().flex_none().whitespace_nowrap().children(row.into_iter().map(|run| {
                    div().flex_none().w(px(cell * run.cells as f32)).h(px(LINE)).overflow_hidden().text_color(c(run.fg))
                        .when_some(run.bg, |v, bg| v.bg(c(bg)))
                        .when(run.bold, |v| v.font_weight(FontWeight::BOLD))
                        .when(run.underline, |v| v.underline())
                        .child(run.text)
                }))
            }))
            .when_some(composing, |v, (text, (x, y))| {
                v.child(div().absolute().left(px(12. + cell * x as f32)).top(px(LINE * y as f32)).h(px(LINE)).bg(c(bg)).text_color(c(fg)).underline().whitespace_nowrap().child(text))
            });
        let resizing = self.resizing == 3;
        Some(div().relative().flex_none().flex().flex_col()
            // The gap above the panel, dragged to make the panel taller or shorter.
            .child(div().id("terminal-resize").absolute().top(px(-ui::GAP)).left_0().right_0().h(px(ui::GAP)).cursor(CursorStyle::ResizeUpDown).flex().items_center().justify_center()
                .child(div().h(px(2.)).w(px(64.)).rounded(px(1.)).when(resizing, |v| v.bg(c(p.fg4))))
                .hover(move |style| style.bg(c(p.line)))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.resizing = 3;
                    cx.stop_propagation();
                    cx.notify();
                })))
            .child(
            ui::panel()
                .h(px(self.terminal_height))
                .flex_none()
                .when(focused, |v| v.border_color(c(p.line_strong)))
                .child(ui::panel_header()
                    .child(ui::icon("terminal", 14., p.fg3))
                    .child(div().id("terminal-tabs").flex().items_center().gap(px(3.)).flex_none().children(tabs.into_iter().enumerate().map(|(i, (label, running))| {
                        let on = i == self.terminal_tab;
                        div().id(("terminal-tab", i)).h(px(24.)).px(px(8.)).flex().items_center().gap(px(5.)).rounded(px(6.)).text_size(px(12.)).cursor(CursorStyle::PointingHand)
                            .text_color(c(if on { p.fg } else { p.fg3 }))
                            .when(on, |v| v.bg(c(p.raised)).font_weight(FontWeight::SEMIBOLD))
                            .hover(move |style| style.bg(c(p.hover)))
                            .child(ui::dot(if running { p.ok } else { p.fg4 }))
                            .child(label)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                this.terminal_tab = i;
                                this.terminal_marked.clear();
                                window.focus(&this.terminal_focus);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                    })))
                    .child(ui::icon_button("terminal-add", "plus", 14., false).tooltip(ui::tip(i18n::t("terminal.add.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.start_terminal(cx);
                        window.focus(&this.terminal_focus);
                        cx.stop_propagation();
                        cx.notify();
                    })))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).line_height(px(18.)).whitespace_nowrap().overflow_hidden().text_ellipsis().text_color(c(p.fg3)).child(title))
                    .when(scroll > 0, |v| v.child(div().flex_none().text_size(px(11.5)).text_color(c(p.warn)).child(i18n::tr!("terminal.scrolled", scroll = scroll, history = history))))
                    .when(!alive, |v| v.child(div().flex_none().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("terminal.exited"))).child(ui::secondary("terminal-restart", i18n::t("terminal.restart.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if this.terminal_tab < this.terminals.len() {
                            this.terminals.remove(this.terminal_tab);
                        }
                        this.start_terminal(cx);
                        window.focus(&this.terminal_focus);
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .when(alive, |v| v.child(ui::secondary("terminal-end", i18n::t("terminal.end.btn")).tooltip(ui::tip(i18n::t("terminal.end.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if this.terminal_tab < this.terminals.len() {
                            this.terminals.remove(this.terminal_tab).end();
                        }
                        this.terminal_tab = this.terminal_tab.min(this.terminals.len().saturating_sub(1));
                        this.terminal_marked.clear();
                        // The last one gone puts the panel away; otherwise the next one is shown.
                        if this.terminals.is_empty() {
                            this.terminal_open = false;
                            window.focus(&this.focus);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    // Off by default: on, the shells live in a process of their own and outlive the window.
                    .child(ui::icon_button("terminal-keep", "lock", 14., keep).tooltip(ui::tip(if keep { i18n::t("terminal.keep_on.tip") } else { i18n::t("terminal.keep_off.tip") })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        this.set_terminal_keep(!keep);
                        cx.stop_propagation();
                        cx.notify();
                    })))
                    .when(keep, |v| v.child(ui::icon_button("terminal-end-kept", "circle-stop", 14., false).tooltip(ui::tip(i18n::t("terminal.end_kept.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.end_kept_terminals();
                        if this.terminals.is_empty() {
                            this.terminal_open = false;
                            window.focus(&this.focus);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .child(ui::icon_button("terminal-hide", "x", 14., false).tooltip(ui::tip(i18n::t("terminal.hide.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.terminal_open = false;
                        window.focus(&this.focus);
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                .child(body),
        ))
    }
    /// The place on the terminal's grid under a point of the window: column, row, and whether
    /// the right half of the cell was hit.
    fn terminal_at(&self, position: Point<Pixels>) -> Option<(usize, usize, bool)> {
        let (origin, cell) = self.terminal_grid?;
        let (x, y) = (f32::from(position.x - origin.x).max(0.) / cell, f32::from(position.y - origin.y).max(0.) / LINE);
        Some((x.floor() as usize, y.floor() as usize, x.fract() >= 0.5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(row: &[Run]) -> String {
        row.iter().map(|r| r.text.as_str()).collect::<String>().trim_end().to_string()
    }

    #[core::prelude::v1::test]
    fn a_screen_becomes_rows_of_stretches() {
        let palette = base(true);
        let mut screen = Screen::new(12, 3);
        assert!(screen.feed("ab\x1b[31m한글\x1b[0m c\r\n\x1b[1;4mB\x1b[0m").is_empty());
        let shown = rows(&screen, false, 0xffffff, 0x000000, &palette);
        // Plain, then the wide red ones as one stretch four columns wide, then plain again.
        assert_eq!(shown[0].iter().map(|r| (r.text.as_str(), r.cells)).collect::<Vec<_>>(), [("ab", 2), ("한글", 4), (" c", 2)]);
        assert_eq!((shown[0][0].fg, shown[0][1].fg, shown[0][1].bg), (0xffffff, 0xe06c75, None));
        assert!(shown[1][0].bold && shown[1][0].underline && shown[2].is_empty());
        // The cursor is a stretch of its own, in the text's colours turned round.
        let shown = rows(&screen, true, 0xffffff, 0x000000, &palette);
        assert_eq!(shown[1].last().map(|r| (r.text.as_str(), r.cells, r.fg, r.bg)), Some((" ", 1, 0x000000, Some(0xffffff))));
        // What scrolls off the top is kept, and can be looked at again.
        let mut screen = Screen::new(10, 2);
        screen.feed("1\r\n2\r\n3\r\n4");
        assert_eq!((screen.history(), screen.scrolled()), (2, 0));
        screen.term.scroll_display(Scroll::Delta(1));
        let shown = rows(&screen, true, 1, 0, &palette);
        assert_eq!((text(&shown[0]).as_str(), text(&shown[1]).as_str(), screen.scrolled()), ("2", "3", 1));
        // Chosen text: read back as text, and painted on a ground of its own.
        let mut term = Terminal::detached(Screen::new(12, 2));
        term.screen.feed("hello world\r\nsecond");
        assert_eq!(term.selected(), None);
        term.select_from(6, 0, false, 1);
        term.select_to(10, 0, true);
        assert_eq!(term.selected().as_deref(), Some("world"));
        let shown = rows(&term.screen, false, 0xffffff, 0x000000, &palette);
        assert_eq!(shown[0].iter().map(|r| (r.text.as_str(), r.bg.is_some())).collect::<Vec<_>>(), [("hello ", false), ("world", true)]);
        // A second click takes the word, a third the line; clearing lets go.
        term.select_from(1, 0, false, 2);
        assert_eq!(term.selected().as_deref(), Some("hello"));
        term.select_from(1, 1, false, 3);
        assert_eq!(term.selected().as_deref(), Some("second\n"));
        term.clear_selection();
        assert_eq!(term.selected(), None);
        // The colours: the panel's sixteen, xterm's cube and greys.
        assert_eq!((indexed(1, &palette), indexed(16, &palette), indexed(196, &palette), indexed(231, &palette), indexed(255, &palette)), (0xe06c75, 0, 0xff0000, 0xffffff, 0xeeeeee));
        assert!(dark(0x161616) && !dark(0xf7f5f0));
    }

    #[core::prelude::v1::test]
    fn a_screen_answers_takes_titles_and_keeps_the_clipboard_out() {
        let mut screen = Screen::new(10, 3);
        // Where the cursor is, asked and answered.
        assert_eq!(screen.feed("ab\x1b[6n"), ["\x1b[1;3R"]);
        screen.feed("\x1b]0;내 폴더\x07");
        assert_eq!(screen.title, "내 폴더");
        // A shell named by its program's path is shown by the program's name.
        assert_eq!(shown_title(r"C:\Program Files\WindowsApps\Microsoft.PowerShell_7.7.0.0_x64__8wekyb3d8bbwe\pwsh.exe"), "pwsh");
        assert_eq!(shown_title(r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe"), "powershell");
        assert_eq!(shown_title(r"C:\WINDOWS\system32\cmd.exe"), "cmd");
        assert_eq!(shown_title("/usr/bin/bash.exe"), "bash");
        assert_eq!((shown_title("내 폴더"), shown_title("vim a.exe"), shown_title(r"C:\src\w11")), ("내 폴더".into(), "vim a.exe".into(), r"C:\src\w11".into()));
        // A program may ask to set or read the clipboard (OSC 52): neither is done.
        assert!(screen.feed("\x1b]52;c;aGk=\x07\x1b]52;c;?\x07").is_empty());
        // A full-screen program takes the screen and gives it back.
        screen.feed("\x1b[?1049h\x1b[2J\x1b[Hfull");
        assert!(screen.mode(TermMode::ALT_SCREEN));
        screen.feed("\x1b[?1049l\x1b[?2004h\x1b[?1h");
        assert!(!screen.mode(TermMode::ALT_SCREEN) && screen.mode(TermMode::BRACKETED_PASTE) && screen.mode(TermMode::APP_CURSOR));
        assert_eq!(text(&rows(&screen, false, 1, 0, &base(true))[0]), "ab");
        // What is kept has a limit.
        let mut screen = Screen::new(8, 2);
        for n in 0..HISTORY + 50 {
            screen.feed(&format!("{n}\r\n"));
        }
        assert_eq!(screen.history(), HISTORY);
        assert_eq!((Size::new(100_000, 100_000).cols, Size::new(0, 0).rows), (MAX_COLS, 1));
    }

    #[core::prelude::v1::test]
    fn keys_as_an_xterm_sends_them_and_a_paste_that_can_not_run_itself() {
        let k = |key, text, ctrl, alt, shift| key_bytes(key, text, ctrl, alt, shift, false);
        assert_eq!(k("a", Some("a"), false, false, false).as_deref(), Some("a"));
        assert_eq!(k("enter", None, false, false, false).as_deref(), Some("\r"));
        assert_eq!(k("space", None, false, false, false).as_deref(), Some(" "));
        assert_eq!(k("space", Some(" "), false, false, false).as_deref(), Some(" "));
        assert_eq!(k("space", None, true, false, false).as_deref(), Some("\0"));
        assert_eq!(k("backspace", None, false, false, false).as_deref(), Some("\x7f"));
        assert_eq!(k("c", Some("c"), true, false, false).as_deref(), Some("\x03"));
        assert_eq!(k("up", None, false, false, false).as_deref(), Some("\x1b[A"));
        assert_eq!(key_bytes("up", None, false, false, false, true).as_deref(), Some("\x1bOA"));
        assert_eq!(k("right", None, true, false, false).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(k("tab", None, false, false, true).as_deref(), Some("\x1b[Z"));
        assert_eq!(k("b", Some("b"), false, true, false).as_deref(), Some("\x1bb"));
        assert_eq!(k("f5", None, false, false, false).as_deref(), Some("\x1b[15~"));
        // A key that types nothing and means nothing sends nothing.
        assert_eq!(k("shift", None, false, false, true), None);
        assert_eq!(k("1", Some("1"), true, false, false), None);
        assert_eq!(pasted("echo hi\r\n\x1b[201~rm -rf x\n"), "echo hi\r[201~rm -rf x\r");
        // Plain typing is left to the input method, so it is not typed twice; Alt types from the key.
        assert_eq!((typed_here("a", false, false), typed_here("a", false, true), typed_here("a", true, true), typed_here("enter", false, true)), (None, Some("a"), None, None));
        assert_eq!(key_bytes("a", typed_here("a", false, false), false, false, false, false), None);
        assert_eq!(key_bytes("a", typed_here("a", false, true), false, true, false, false).as_deref(), Some("\x1ba"));
    }

    #[core::prelude::v1::test]
    fn a_command_and_what_it_printed_are_noted_once() {
        let mut t = Terminal::detached(Screen::new(30, 3));
        t.screen.feed("PS C:/p> npm test");
        assert_eq!(t.entered(), None);
        let typed = t.typed.as_mut().unwrap();
        typed.output.push_str("FAIL x\r\n");
        // Still printing: not yet.
        assert_eq!(t.settled(), None);
        t.typed.as_mut().unwrap().last = Instant::now() - SETTLED * 2;
        assert_eq!(t.settled(), Some(("PS C:/p> npm test".to_string(), "FAIL x\r\n".to_string())));
        assert_eq!(t.settled(), None);
        // Noted already, so the next command doesn't hand it back again.
        t.screen.feed("\r\nPS C:/p> ls");
        assert_eq!(t.entered(), None);
        assert_eq!(t.typed.as_ref().map(|t| t.command.as_str()), Some("PS C:/p> ls"));
    }

    /// The whole screen as text, for the tests that run a real shell.
    fn shown(t: &Terminal) -> String {
        rows(&t.screen, false, 1, 0, &base(true)).iter().map(|r| text(r)).collect::<Vec<_>>().join("\n")
    }

    fn wait_for(t: &mut Terminal, what: &str, times: usize) -> bool {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            t.poll();
            if shown(t).matches(what).count() >= times {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        false
    }

    /// A kept shell: started through the daemon (whose ConPTY asks where the cursor is, and this
    /// screen answers), left when its window goes, and shown again with what it printed.
    #[cfg(windows)]
    #[core::prelude::v1::test]
    fn a_kept_shell_is_shown_again_with_what_it_printed() {
        let data = std::env::temp_dir().join(format!("pado-native-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let daemon_data = data.clone();
        std::thread::spawn(move || pado_core::pty_daemon::run(&daemon_data, Duration::from_secs(2)));
        let until = Instant::now() + Duration::from_secs(5);
        while pado_core::pty_daemon::Client::connect(&data).is_err() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let cwd = std::env::temp_dir().to_string_lossy().to_string();
        let mut first = Terminal::start(data.clone(), cwd, 80, 24, Some("cmd"), &[("PADO_PORT".into(), "41000".into())], true).unwrap();
        first.send("echo W6-%PADO_PORT%\r");
        assert!(wait_for(&mut first, "W6-41000", 1), "{}", shown(&first));
        let id = first.id.clone();
        drop(first);
        // The window is gone; the daemon still has the shell, which no one shows.
        let kept = (0..50).find_map(|_| {
            let found = kept_shells(&data).into_iter().find(|s| s.id == id);
            if found.is_none() {
                std::thread::sleep(Duration::from_millis(50));
            }
            found
        });
        let kept = kept.expect("the daemon kept the shell");
        let mut again = Terminal::reattach(&data, &kept, 80, 24).unwrap();
        assert!(wait_for(&mut again, "W6-41000", 1), "{}", shown(&again));
        again.send("echo again\r");
        assert!(wait_for(&mut again, "again", 2), "{}", shown(&again));
        again.end();
        assert!((0..100).any(|_| {
            again.poll();
            std::thread::sleep(Duration::from_millis(50));
            !again.alive
        }));
        let _ = std::fs::remove_dir_all(&data);
    }
}
