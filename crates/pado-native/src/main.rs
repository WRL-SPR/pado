//! Pado's native workbench. The editor uses pado-editor and pado-lsp;
//! workspace views reuse pado-core stores/processes and the shared chart service.
//! Product parity and actual-window verification are tracked in docs/native-editor.md.
//!
//! Written from gpui's own examples and documentation (Apache-2.0). Zed's `editor` crate (GPL) was
//! not read.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod i18n;
mod crash;
mod acp;
mod cli;
mod ai;
mod finder;
mod commands;
mod split;
mod search;
mod skillfetch;
mod vsixfetch;
mod git_info;
mod disk;
mod md;
mod workspace;
mod native_ui;
mod chartview;
mod terminal;
mod theme;
mod settings_meta;
mod snippets;
mod completion;
mod ui;
mod line_changes;
mod usage;

use std::io::BufReader;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use gpui::{
    App, Application, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathPromptOptions, Pixels, PromptLevel, Point, ScrollWheelEvent, ShapedLine, SharedString, Style, TextRun, TitlebarOptions, UTF16Selection,
    Window, WindowBounds, WindowControlArea, WindowOptions, actions, div, fill, font, point, prelude::*, px, relative, size,
};
use pado_editor::buffer::Done;
use pado_editor::fold::Folds;
use pado_editor::cursors::{self, Outcome};
use pado_editor::{Buffer, Change, Kind, Sel, Syntax, Tabs, Tree};
use std::collections::HashMap;
use pado_lsp::{Client, Diagnostic, Event, Launch, Place};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use ropey::Rope;

actions!(
    editor,
    [
        Backspace, Delete, Left, Right, Up, Down, Home, End, DocStart, DocEnd, SelectDocStart, SelectDocEnd, PageUp, PageDown, SelectLeft, SelectRight, SelectUp, SelectDown,
        SelectHome, SelectEnd, SelectAll, Enter, Newline, Tab, Copy, Cut, Paste, Undo, Redo, Save, Open, Quit, GoToDefinition, FindReferences, Describe, GoBack, NextTab, PrevTab, CloseTab, ToggleSidebar, MoveLineUp, MoveLineDown, CopyLineDown, DeleteLine, CursorAbove, CursorBelow, SelectNext, OneCursor, RequestCompletion, AcceptWord, AcceptLine, SuggestLonger, InlineEdit, FileHistory, QuickOpen, FocusAgent, ToggleModelPicker, OpenSettings, FindText, FindFolder, FindNext, FindPrevious, ReplaceText, ToggleCase, ToggleWord, ToggleRegex, ToggleTerminal, GoToBracket, NewFile, RenameFile, DeleteFile, SnippetBack, ShowCompletions,
        WordLeft, WordRight, SelectWordLeft, SelectWordRight, DeleteWordLeft, DeleteWordRight, ToggleComment, CommandPalette,
        Fold, Unfold, FoldAll, UnfoldAll, SplitEditor, FocusLeftPane, FocusRightPane, ToggleBoard, ToggleReview, StartSample, NextChange, PrevChange,
    ]
);

static START: OnceLock<Instant> = OnceLock::new();
const PLAIN: u32 = 0xd7dae0;
fn rgb(value:u32)->gpui::Rgba{gpui::rgb(theme::remap(value))}
fn rgba(value:u32)->gpui::Rgba{gpui::rgba((theme::remap(value>>8)<<8)|(value&255))}

/// The colour of each kind of code (Pado Ink, after One Dark).
fn colour(kind: Kind) -> u32 {
    theme::syntax(kind)
}
const GUTTER: f32 = 64.;
fn gutter() -> f32 { if theme::editor_prefs().line_numbers { GUTTER } else { 18. } }
/// Where a fold's triangle is drawn, from the editor's left: at the gutter's right edge.
fn fold_mark_x() -> f32 { gutter() - 14. }
/// How wide the strip at the editor's right edge is where the scroll bar sits.
const SCROLL_BAR: f32 = 12.;
const ASYNC_SYNTAX_BYTES: usize = 128 * 1024;

/// An open file that isn't the one being shown: its text, its undo, and where the cursor was.
struct Doc {
    more: Vec<Sel>,
    buffer: Buffer,
    syntax: Option<Syntax>,
    crlf: bool,
    problems: Vec<Diagnostic>,
    anchor: usize,
    head: usize,
    scroll: f32,
    folds: Folds,
}

/// The folder a file belongs to: the nearest one above it that is a project.
fn project_root(path: &std::path::Path) -> PathBuf {
    path.ancestors()
        .skip(1)
        .find(|d| [".git", "Cargo.toml", "package.json", "pyproject.toml"].iter().any(|m| d.join(m).exists()))
        .or(path.parent())
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

struct Editor {
    workspace: Option<workspace::Workspace>,
    native_input_bounds: Option<Bounds<Pixels>>,
    native_input_focus: FocusHandle,
    /// The first-run guide's card, which takes Enter and Esc while it is open.
    onboarding_focus: FocusHandle,
    /// The first-run guide's list, and whether more of it is below what is shown (looked at each tick).
    onboarding_scroll: gpui::ScrollHandle,
    onboarding_more: bool,
    /// The open file's changed lines, for the gutter (`line_changes`).
    line_changes: line_changes::LineChanges,
    /// The review tab, there while the review's multibuffer is open: whether it is in front,
    /// whether the multibuffer was open at the last tick, whether it is to take the keys at the
    /// next frame, and its focus and scroll.
    review_active: bool,
    review_seen: bool,
    focus_review: bool,
    review_focus: FocusHandle,
    review_scroll: gpui::ScrollHandle,
    /// The badges in the status bar: tasks that were running at the last frame, and how many
    /// finished since the tasks were last looked at (the one selected, others in the background),
    /// and the gate's questions with whether their badge is on.
    badge_busy: Vec<String>,
    badge_done: (usize, usize),
    badge_gates: (usize, bool),
    /// The terminal under the editor, once one was opened; it keeps running while hidden.
    terminals: Vec<terminal::Terminal>,
    /// Which of them the panel shows.
    terminal_tab: usize,
    terminal_open: bool,
    terminal_focus: FocusHandle,
    /// How many columns and rows fit the panel as last drawn.
    terminal_size: (usize, usize),
    terminal_height: f32,
    /// What an input method is composing in the terminal, not yet sent to the shell.
    terminal_marked: String,
    /// Where the terminal's cursor is in the window, for the input method's own window.
    terminal_caret: Option<Bounds<Pixels>>,
    /// Where the terminal's grid starts in the window and how wide a column is, to tell which
    /// cell the mouse is on.
    terminal_grid: Option<(Point<Pixels>, f32)>,
    /// The left button went down in the terminal and is choosing text.
    terminal_selecting: bool,
    document_epoch: u64,
    syntax_job: Option<Receiver<(PathBuf, u64, u64, Option<Syntax>)>>,
    syntax_requested: Option<(PathBuf, u64, u64)>,
    git_info: Option<git_info::Info>,
    git_job: Option<(u64, Receiver<git_info::Info>)>,
    git_requested: Option<(PathBuf, u64, usize)>,
    history_open: bool,
    history_patch: Option<String>,
    patch_job: Option<(PathBuf, Receiver<Result<String, String>>)>,
    suggestion: Option<ai::Suggestion>,
    /// The snippet being filled in (`snippets`), with Tab going from place to place.
    snippet: Option<snippets::Active>,
    /// The list of what could go at the cursor, and the help with a call's arguments (`completion`).
    completion: completion::State,
    ai_job: Option<Receiver<Result<ai::Suggestion, String>>>,
    ai_epoch: u64,
    ai_changed: Instant,
    ai_requested: Option<ai::Stamp>,
    /// The file and its text at the last line completion asked for, to tell the index what was
    /// changed since. One file's text, replaced each time.
    ai_seen: Option<(PathBuf, String)>,
    /// The other open files whose unsaved text the index was last given, so they can be given
    /// back to what the folder holds once they are saved or closed.
    ai_held: Vec<PathBuf>,
    ai_prompt: Option<ai::Prompt>,
    /// Said to the line completion under way once the user types on.
    ai_cancel: Option<ai::provider::CancelToken>,
    /// When the last few keys were typed, to tell fast typing (no request until it slows).
    ai_keys: Vec<Instant>,
    /// The kept provider chain and counts have been read (once a workspace is there).
    ai_loaded: bool,
    /// The agent kept for "suggest more" (Alt+\), started at the first press.
    ai_longer: Option<ai::agent::Agent>,
    /// Its answer under way, for the cursor it was asked at.
    ai_longer_job: Option<(ai::Stamp, String, Receiver<Result<String, String>>)>,
    /// When the counts were last looked at for keeping.
    ai_saved: Instant,
    focus: FocusHandle,
    /// The open files as tabs; the active one's text is in the fields below, the others' in `parked`.
    tabs: Tabs,
    tab_scroll: gpui::ScrollHandle,
    parked: HashMap<PathBuf, Doc>,
    /// The folder down the side; None when a lone file was opened from nowhere.
    tree: Option<Tree>,
    /// The quick-open box's last full list, and the folder it is of (`finder::Finder::to_keep`).
    files_kept: Option<(PathBuf, Vec<String>)>,
    sidebar: bool,
    /// The box that opens a file by a few letters of its name, while it is up.
    finder: Option<finder::Finder>,
    last_find: String,
    /// The last choice about case, kept while the app runs.
    find_ignore_case: bool,
    find_word: bool,
    find_regex: bool,
    /// What a folder-wide replacement is waiting on a second press for: the search as it was then.
    folder_armed: Option<String>,
    /// The last folder-wide replacement, to take back.
    folder_undo: Option<Vec<search::Rewritten>>,
    search_next: Option<bool>,
    /// When each open file was last written on disk, as Pado last read or saved it: a file that
    /// has changed since (an agent, a terminal) is read again. Only open files are in here.
    on_disk: HashMap<PathBuf, std::time::SystemTime>,
    /// Open files with unsaved edits that something else has written since: the user was told
    /// once, and saving asks first.
    outside: std::collections::HashSet<PathBuf>,
    finder_focus: FocusHandle,
    finder_bounds: Option<Bounds<Pixels>>,
    /// How wide the tree and the work panel are; the user drags the gap beside them.
    side_width: f32,
    structure_view: bool,
    /// The explorer header's "⋯" menu is open: the buttons that did not fit beside the folder's name.
    tree_more: bool,
    chat_options: bool,
    panel_width: f32,
    /// Which of the two is being dragged: 1 the tree, 2 the work panel.
    resizing: u8,
    /// The scroll bar of the editor is being dragged.
    scrolling: bool,
    /// The conversation follows its newest message.
    chat_scroll: gpui::ScrollHandle,
    chat_seen: (Option<String>, usize),
    /// The settings, scrolled to a setting a search went to.
    settings_scroll: gpui::ScrollHandle,
    /// The unsaved tab the user was just warned about closing.
    armed: Option<PathBuf>,
    /// The file a save is held for: it changed on disk since the editor read it.
    overwriting: Option<PathBuf>,
    /// The cursors besides the main one (`anchor`, `head`).
    more: Vec<Sel>,
    /// Git's answer on its way, and how long since it was last asked.
    changes: Option<Receiver<HashMap<String, Change>>>,
    since_git: u32,
    buffer: Buffer,
    /// The file's syntax, for its colours; None for a language Pado has no grammar for.
    syntax: Option<Syntax>,
    path: Option<PathBuf>,
    crlf: bool,
    /// The file's language server, once it has started; and the one still starting.
    server: Option<(Launch, Client)>,
    starting: Option<(Launch, Receiver<Result<Client, String>>)>,
    /// The text changed since the server was last told.
    unsent: bool,
    /// What the server finds wrong with this file.
    problems: Vec<Diagnostic>,
    /// Questions out to the server: (definition, references, description).
    asked: (Option<u64>, Option<u64>, Option<u64>),
    /// Where the cursor was before each jump, to go back to.
    trail: Vec<(PathBuf, usize)>,
    /// The selection, in chars: `anchor` stays, `head` is the cursor.
    anchor: usize,
    head: usize,
    /// Text an input method is still composing, in chars.
    marked: Option<Range<usize>>,
    /// The first row shown: a line, unless lines above it are folded away.
    scroll: f32,
    /// What is folded away in the file shown.
    folds: Folds,
    /// The editor split in two (Ctrl+\): the other side's view, and where it was last drawn.
    split: split::Split,
    other_bounds: Option<Bounds<Pixels>>,
    goal_col: Option<usize>,
    selecting: bool,
    note: SharedString,
    // From the last paint, for the mouse and the input method.
    bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    rows: usize,
    shown: Vec<(usize, ShapedLine)>,
    reported: bool,
}

impl Editor {
    fn new(cx: &mut Context<Self>) -> Self {
        // The server answers when it answers; the window looks in on it a few times a second.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                if this.update(cx, |editor, cx| editor.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Smooth 30fps animation only while an agent/measurement runs.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                if this
                    .update(cx, |editor, cx| {
                        let busy_anim = editor.workspace.as_ref().is_some_and(|w| !w.busy.is_empty() || w.measuring || w.checking_together);
                        if busy_anim {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Editor {
            workspace: None,
            native_input_bounds: None,
            native_input_focus: cx.focus_handle(),
            onboarding_focus: cx.focus_handle(),
            onboarding_scroll: gpui::ScrollHandle::new(),
            onboarding_more: false,
            line_changes: Default::default(),
            review_active: false,
            review_seen: false,
            focus_review: false,
            review_focus: cx.focus_handle(),
            review_scroll: gpui::ScrollHandle::new(),
            badge_busy: vec![],
            badge_done: (0, 0),
            badge_gates: (0, false),
            terminals: vec![],
            terminal_tab: 0,
            terminal_open: false,
            terminal_focus: cx.focus_handle(),
            terminal_size: (100, 12),
            terminal_height: 260.,
            terminal_marked: String::new(),
            terminal_caret: None,
            terminal_grid: None,
            terminal_selecting: false,
            document_epoch: 0,
            syntax_job: None,
            syntax_requested: None,
            git_info: None,
            git_job: None,
            git_requested: None,
            history_open: false,
            history_patch: None,
            patch_job: None,
            suggestion: None,
            snippet: None,
            completion: completion::State::default(),
            ai_job: None,
            ai_epoch: 0,
            ai_changed: Instant::now(),
            ai_requested: None,
            ai_seen: None,
            ai_held: vec![],
            ai_prompt: None,
            ai_cancel: None,
            ai_keys: vec![],
            ai_loaded: false,
            ai_longer: None,
            ai_longer_job: None,
            ai_saved: Instant::now(),
            focus: cx.focus_handle(),
            tabs: Tabs::default(),
            tab_scroll: gpui::ScrollHandle::new(),
            parked: HashMap::new(),
            tree: None,
            files_kept: None,
            sidebar: true,
            finder: None,
            last_find: String::new(),
            find_ignore_case: false,
            find_word: false,
            find_regex: false,
            folder_armed: None,
            folder_undo: None,
            search_next: None,
            on_disk: HashMap::new(),
            outside: Default::default(),
            finder_focus: cx.focus_handle(),
            finder_bounds: None,
            side_width: 215.,
            structure_view: true,
            tree_more: false,
            chat_options: false,
            panel_width: 320.,
            resizing: 0,
            scrolling: false,
            chat_scroll: gpui::ScrollHandle::new(),
            chat_seen: (None, 0),
            settings_scroll: gpui::ScrollHandle::new(),
            armed: None,
            overwriting: None,
            more: vec![],
            changes: None,
            since_git: u32::MAX / 2,
            buffer: Buffer::default(),
            syntax: None,
            path: None,
            crlf: cfg!(windows),
            server: None,
            starting: None,
            unsent: false,
            problems: vec![],
            asked: (None, None, None),
            trail: vec![],
            anchor: 0,
            head: 0,
            marked: None,
            scroll: 0.,
            folds: Folds::default(),
            split: split::Split::default(),
            other_bounds: None,
            goal_col: None,
            selecting: false,
            note: i18n::t("editor.note.start").into(),
            bounds: None,
            line_height: px(20.),
            rows: 1,
            shown: vec![],
            reported: false,
        }
    }

    /// What is being shown, put aside so another file can take its place.
    fn park(&mut self) -> Doc {
        Doc {
            more: std::mem::take(&mut self.more),
            buffer: std::mem::take(&mut self.buffer),
            syntax: self.syntax.take(),
            crlf: self.crlf,
            problems: std::mem::take(&mut self.problems),
            anchor: self.anchor,
            head: self.head,
            scroll: self.scroll,
            folds: std::mem::take(&mut self.folds),
        }
    }

    fn resume(&mut self, doc: Doc) {
        self.more = doc.more;
        self.buffer = doc.buffer;
        self.syntax = doc.syntax;
        self.crlf = doc.crlf;
        self.problems = doc.problems;
        (self.anchor, self.head, self.scroll) = (doc.anchor, doc.head, doc.scroll);
        self.folds = doc.folds;
        (self.marked, self.goal_col, self.unsent, self.asked) = (None, None, false, (None, None, None));
    }

    /// Shows a file: the tab it already has, with its text and cursor as they were left, or a new
    /// tab read from disk. A file that can't be read leaves everything as it was.
    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A file brought up goes in front of the review tab.
        self.review_active = false;
        if self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &path)) {
            return;
        }
        self.invalidate_ai();
        self.ai_prompt = None;
        self.document_epoch = self.document_epoch.wrapping_add(1);
        self.git_requested = None;
        self.syntax_requested = None;
        self.git_info = None;
        self.history_patch = None;
        let tab = self.tabs.position(&path).map(|i| self.tabs.paths()[i].clone());
        let old = self.path.clone();
        let put_aside = old.as_ref().map(|_| self.park());
        let shown = match tab.as_ref().and_then(|t| self.parked.remove(t).map(|doc| (t.clone(), doc))) {
            Some((target, doc)) => {
                self.resume(doc);
                self.serve(&target);
                self.path = Some(target);
                // What was said about the file before is not about this one.
                self.note = i18n::tr!("editor.note.lines", len_lines = self.text().len_lines()).into();
                true
            }
            None => self.read_in(path),
        };
        match (shown, put_aside) {
            (true, aside) => {
                if let (Some(old), Some(doc)) = (old, aside) {
                    self.parked.insert(old, doc);
                }
                if let Some(now) = self.path.clone() {
                    self.tabs.open(&now);
                    if let Some(index) = self.tabs.active_index() {
                        self.tab_scroll.scroll_to_item(index);
                    }
                    if let Some(tree) = &mut self.tree {
                        tree.reveal(&now);
                    }
                }
            }
            (false, Some(doc)) => self.resume(doc),
            (false, None) => {}
        }
        cx.notify();
    }

    fn tab_click(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.paths().get(index).cloned() {
            self.load(path, cx);
        }
    }

    /// Unsaved changes require an explicit choice, never a repeated close click.
    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.paths().get(index).cloned() else { return };
        let active = self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &path));
        let dirty = if active { self.buffer.dirty() } else { self.parked.get(&path).is_some_and(|d| d.buffer.dirty()) };
        if dirty {
            self.note = i18n::tr!("editor.note.unsaved", file_name = file_name(&path)).into();
            self.armed = Some(path);
            return cx.notify();
        }
        self.finish_close(index, cx);
    }

    fn finish_close(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.paths().get(index).cloned() else { return };
        let active = self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &path));
        self.armed = None;
        self.tabs.close(index);
        self.parked.remove(&path);
        if active {
            if let Some((_, client)) = &mut self.server {
                client.close(&path);
            }
            drop(self.park());
            self.path = None;
            (self.anchor, self.head, self.scroll, self.marked) = (0, 0, 0., None);
            self.note = "".into();
            if let Some(next) = self.tabs.active().map(PathBuf::from) {
                self.load(next, cx);
            }
        }
        cx.notify();
    }

    fn tree_click(&mut self, path: PathBuf, folder: bool, cx: &mut Context<Self>) {
        self.tree_more = false;
        if folder {
            if let Some(tree) = &mut self.tree {
                tree.toggle(&path);
            }
            cx.notify();
        } else {
            self.load(path, cx);
        }
    }

    /// Remembers when `path` was last written, as of now.
    fn stamp(&mut self, path: &std::path::Path) {
        match std::fs::metadata(path).and_then(|m| m.modified()) {
            Ok(time) => { self.on_disk.insert(path.to_path_buf(), time); }
            Err(_) => { self.on_disk.remove(path); }
        }
        self.outside.remove(path);
        // Closed files are forgotten, so this never holds more than the tabs.
        let open: Vec<PathBuf> = self.tabs.paths().to_vec();
        self.on_disk.retain(|p, _| p == path || open.contains(p));
        self.outside.retain(|p| open.contains(p));
    }
    /// The file being shown was written by something else since Pado read it: an agent's edit
    /// must not sit unseen behind old text. Unchanged text is read again where the cursor is;
    /// text with unsaved edits is left alone, the user is told, and saving asks before it writes
    /// over the change (the time Pado read the file is kept until then).
    fn follow_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        let Ok(now) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
            // Gone from disk since Pado read it: the text stays, and saving puts the file back.
            if self.on_disk.remove(&path).is_some() && !path.exists() {
                self.note = i18n::t("editor.note.deleted_outside").into();
                cx.notify();
            }
            return;
        };
        if self.on_disk.get(&path).is_none_or(|seen| *seen == now) {
            return;
        }
        if self.buffer.dirty() {
            if self.outside.insert(path) {
                self.note = i18n::t("editor.note.changed_outside").into();
                cx.notify();
            }
            return;
        }
        self.read_again(path, now, cx);
    }
    /// The file's text as it is on disk now (written at `now`), the cursor kept on its line.
    fn read_again(&mut self, path: PathBuf, now: std::time::SystemTime, cx: &mut Context<Self>) {
        self.on_disk.insert(path.clone(), now);
        self.outside.remove(&path);
        let Ok(text) = std::fs::File::open(&path).and_then(|f| Rope::from_reader(BufReader::new(f))) else { return };
        if text == *self.text() {
            return;
        }
        let (line, col) = self.position(self.head);
        self.invalidate_ai();
        self.syntax = if text.len_bytes() <= ASYNC_SYNTAX_BYTES { Syntax::new(&path.to_string_lossy(), &text) } else { None };
        self.syntax_requested = None;
        self.buffer = Buffer::from_rope(text);
        self.document_epoch = self.document_epoch.wrapping_add(1);
        self.git_requested = None;
        self.git_info = None;
        self.more.clear();
        self.marked = None;
        // The cursor stays on its line as far as the new text has one.
        let line = line.min(self.text().len_lines().saturating_sub(1));
        self.head = self.offset(line, col.min(self.line_len(line)));
        self.anchor = self.head;
        self.folds.unfold_all();
        self.scroll = self.scroll.min(self.text().len_lines().saturating_sub(1) as f32);
        self.problems.clear();
        self.unsent = true;
        self.note = i18n::t("editor.note.reloaded").into();
        cx.notify();
    }
    /// Reads a file from disk into the fields; false when it couldn't be read.
    fn read_in(&mut self, path: PathBuf) -> bool {
        match std::fs::File::open(&path).and_then(|f| Rope::from_reader(BufReader::new(f))) {
            Ok(text) => {
                self.crlf = text.lines().next().is_some_and(|l| l.len_chars() >= 2 && l.char(l.len_chars() - 2) == '\r');
                self.syntax = if text.len_bytes() <= ASYNC_SYNTAX_BYTES { Syntax::new(&path.to_string_lossy(), &text) } else { None };
                self.buffer = Buffer::from_rope(text);
                self.note = self.opened_note();
                self.serve(&path);
                self.stamp(&path);
                self.path = Some(path);
                self.problems.clear();
                self.asked = (None, None, None);
                (self.anchor, self.head, self.scroll, self.marked) = (0, 0, 0., None);
                self.folds.unfold_all();
                self.more.clear();
                true
            }
            Err(e) => {
                self.note = i18n::tr!("editor.note.open_failed", file_name = file_name(&path), e = e).into();
                false
            }
        }
    }

    /// What the status line says of a file just opened: its lines, and whether it has colours.
    fn opened_note(&self) -> SharedString {
        i18n::tr!("editor.note.lines_more", len_lines = self.text().len_lines(), v = if self.syntax.is_some() { "" } else if self.text().len_bytes() > pado_editor::syntax::MAX_BYTES { i18n::t("editor.note.no_color_big") } else { i18n::t("editor.note.no_color") }).into()
    }

    /// Makes sure the language server for `path` is running and knows the file; the one for
    /// another language is let go. Starting takes a moment, so it happens off the window's thread.
    fn serve(&mut self, path: &std::path::Path) {
        // Large files keep editing responsive instead of flooding a server's stdin on the UI thread.
        if self.text().len_bytes() > 1024*1024 {
            self.server = None;
            self.starting = None;
            return;
        }
        let servers = workspace::lsp_servers::servers_dir();
        // A server the user named in their settings comes before Pado's own for its files.
        let name = path.to_string_lossy();
        let theirs = pado_lsp::user_launch(&name, &workspace::lsp_servers::user_servers(), pado_index::grammar::language_id(&name));
        let mine = theirs.is_none();
        let launch = theirs.or_else(|| pado_lsp::launch_for(&name, &servers));
        if let (Some((_, client)), Some(old)) = (&mut self.server, &self.path) {
            client.close(old);
        }
        let Some(launch) = launch else {
            self.server = None;
            self.starting = None;
            return;
        };
        let text = self.buffer.text().to_string();
        if let Some((running, client)) = &mut self.server {
            if running.program == launch.program && running.args == launch.args {
                client.open(path, &text);
                return;
            }
        }
        self.server = None;
        // The folder the server looks at: the one in the tree, or the project the file is in.
        let root = self.tree.as_ref().map(|t| t.root().to_path_buf()).filter(|r| path.starts_with(r)).unwrap_or_else(|| project_root(path));
        let (send, receive) = std::sync::mpsc::channel();
        let starting = launch.clone();
        let used = pado_core::servers::of_language(&launch.language).filter(|_| mine);
        std::thread::spawn(move || {
            // Written down so a server nobody starts any more can be offered for removal.
            if let Some(id) = used {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                pado_core::servers::note_used(&servers, id, now);
            }
            let _ = send.send(Client::start(&starting, &root, Duration::from_secs(30)));
        });
        self.starting = Some((launch, receive));
    }

    /// Looks in on the server: has it started, has the text it knows gone stale, what has it said.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_mut().is_some_and(|w| w.poll()) { cx.notify(); }
        // The sample's tip moves on when what it asked for is done; a review it opens shows the tabs' text.
        if self.workspace.as_mut().is_some_and(|w| w.advance_tour()) { self.sync_tabs(); cx.notify(); }
        // The review's multibuffer, once opened (by its button, a report's line, the sample), is
        // a tab in the middle and comes to the front; closed, its tab goes.
        let review_open = self.workspace.as_ref().is_some_and(|w| w.multibuffer.is_some());
        if review_open && !self.review_seen {
            self.show_review_tab(cx);
        }
        if !review_open && self.review_active {
            self.review_active = false;
            cx.notify();
        }
        self.review_seen = review_open;
        self.tick_line_changes(cx);
        if self.workspace.as_mut().is_some_and(|w| w.update.poll()) { cx.notify(); }
        // How far the guide's list reaches past its box is known only once it is drawn.
        let more = self.workspace.as_ref().is_some_and(|w| w.onboarding.is_some()) && self.onboarding_scroll.max_offset().height + self.onboarding_scroll.offset().y > px(4.);
        if more != self.onboarding_more {
            self.onboarding_more = more;
            cx.notify();
        }
        self.keep_layout();
        // The box's list is kept for the folder it was of, and let go once another is open.
        if self.files_kept.as_ref().is_some_and(|(r, _)| self.tree.as_ref().is_none_or(|t| t.root() != r)) { self.files_kept = None; }
        if let Some(kept) = self.finder.as_mut().and_then(|f| f.to_keep()) { self.files_kept = Some(kept); }
        if self.finder.as_mut().is_some_and(|f| f.poll()) {
            if let Some(back) = self.search_next {
                if let Some(f) = self.finder.as_mut().filter(|f| f.content.as_ref().is_some_and(|s| !s.waiting())) {
                    if let Some(content) = &f.content {
                        f.at = if back {
                            content.results.hits.iter().rposition(|h| h.found.range.start < self.anchor.min(self.head)).unwrap_or(content.results.hits.len().saturating_sub(1))
                        } else {
                            content.results.hits.iter().position(|h| h.found.range.start >= self.anchor.max(self.head)).unwrap_or(0)
                        };
                    }
                    self.search_next = None;
                    // No Window is needed for selection; focus returns on the next explicit action.
                    self.apply_search_hit(cx);
                    self.finder = None;
                }
            }
            cx.notify();
        }
        // The wave that shows an agent at work moves with this tick, and only while one works.
        if self.workspace.as_ref().is_some_and(|w| !w.busy.is_empty() || w.measuring || w.checking_together) { cx.notify(); }
        if let Some(job) = &self.syntax_job {
            match job.try_recv() {
                Ok((path, epoch, revision, syntax)) => {
                    self.syntax_job = None;
                    if self.path.as_ref() == Some(&path) && self.document_epoch == epoch && self.buffer.revision() == revision {
                        // The note the file opened with no longer says it has no colours.
                        let opened = self.opened_note();
                        self.syntax = syntax;
                        if self.note == opened { self.note = self.opened_note(); }
                        cx.notify();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.syntax_job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // A big file is parsed off the window's thread, again once typing pauses; meanwhile its
        // colours move with the text (`settle`), and the tree they came from is parsed on from.
        if self.text().len_bytes() > ASYNC_SYNTAX_BYTES && self.text().len_bytes() <= pado_editor::syntax::MAX_BYTES && self.syntax_job.is_none() && self.ai_changed.elapsed()>=Duration::from_millis(350)
            && let Some(path) = &self.path {
            let stamp = (path.clone(),self.document_epoch,self.buffer.revision());
            if self.syntax_requested.as_ref()!=Some(&stamp) {
                let (path,epoch,revision)=stamp.clone();
                let text=self.text().clone();
                let (send,receive)=std::sync::mpsc::channel();
                let fork=self.syntax.as_ref().and_then(Syntax::fork);
                std::thread::spawn(move || {
                    let syntax=match fork { Some(mut s) => { s.reparse(&text); Some(s) } None => Syntax::new(&path.to_string_lossy(),&text) };
                    let _=send.send((path,epoch,revision,syntax));
                });
                self.syntax_job=Some(receive);
                self.syntax_requested=Some(stamp);
            }
        }
        self.tick_git(cx);
        // The kept providers and their counts, read once there is somewhere they are kept.
        if !self.ai_loaded && let Some(w) = &self.workspace {
            w.load_completion();
            self.ai_loaded = true;
        }
        if let Some(job) = &self.ai_job {
            match job.try_recv() {
                Ok(result) => {
                    self.ai_job = None;
                    self.ai_cancel = None;
                    match result {
                        Ok(s) if self.ai_stamp().as_ref() == Some(&s.stamp) => {
                            // A model with nothing to add says so with an empty line: then there
                            // is no suggestion, and the status line must not say there is one.
                            if s.editing || !s.replacement.is_empty() {
                                if !s.editing {
                                    ai::provider::stats::shown(&s.provider);
                                }
                                self.note = Self::suggestion_note(&s, self.text()).into();
                                self.suggestion = Some(s);
                            } else if self.note.starts_with(i18n::t("editor.ai.prefix")) {
                                self.note = "".into();
                            }
                        }
                        Ok(_) => {}
                        // Given up on because the user typed on: nothing to say.
                        Err(message) if message.is_empty() => {}
                        Err(message) => self.note = message.into(),
                    }
                    cx.notify();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.ai_job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.tick_longer(cx);
        // The counts go to disk when they changed, about every few seconds at most.
        if self.ai_saved.elapsed() >= Duration::from_secs(5) && let Some(w) = &self.workspace {
            self.ai_saved = Instant::now();
            w.save_completion_stats();
        }
        // Turned off in settings: a suggestion already on screen goes too.
        if !ai::configured(false) && self.suggestion.as_ref().is_some_and(|s| !s.editing) {
            self.suggestion = None;
            // The status line's word about it goes with it.
            if self.note.starts_with(i18n::t("editor.ai.prefix")) {
                self.note = "".into();
            }
            cx.notify();
        }
        if ai::configured(false) && self.ai_prompt.is_none() && self.ai_job.is_none() && self.marked.is_none() && self.more.is_empty() && self.selection().is_empty()
            && self.suggestion.is_none() && self.ai_longer_job.is_none() && self.ai_stamp().is_some() && self.ai_requested != self.ai_stamp()
            && self.ai_changed.elapsed() >= ai::inline::pause_for(&self.ai_keys.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()) {
            // Not asked inside a comment or a string: the gate is passed for this cursor all the same.
            if self.quiet_here() {
                self.ai_requested = self.ai_stamp();
            } else {
                self.start_ai(None, cx);
            }
        }
        if let Some(receive) = &self.changes {
            match receive.try_recv() {
                Ok(changes) => {
                    if let Some(tree) = &mut self.tree {
                        // A file made or removed outside the window (by an agent, a terminal) shows
                        // up with the same look that asks git: the open folders are read again.
                        tree.refresh();
                        // What git says moved (a commit outside, a file put back): a review on
                        // screen reads the folder again rather than show what is already gone.
                        if tree.set_changes(changes)
                            && let Some(w) = self.workspace.as_mut()
                            && w.open && w.view == workspace::View::Review
                        {
                            w.request_review();
                        }
                    }
                    self.changes = None;
                    self.follow_disk(cx);
                    // What changed may have been committed, or a turn ended: the gutter's base again.
                    self.request_line_changes();
                    cx.notify();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.changes = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.since_git = self.since_git.saturating_add(1);
        // About every three seconds, and never two at once.
        if self.since_git > 25 && self.changes.is_none() {
            if let Some(root) = self.tree.as_ref().map(|t| t.root().to_path_buf()) {
                self.since_git = 0;
                let (send, receive) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = send.send(pado_editor::workspace::git_changes(&root));
                });
                self.changes = Some(receive);
            }
        }
        // A language server just put in place starts for the open file; one that couldn't be says why.
        if let Some((_, done)) = workspace::lsp_servers::take_done() {
            match done { Ok(()) => if let Some(path) = self.path.clone() { self.serve(&path) }, Err(why) => self.note = why.into() }
            cx.notify();
        }
        if let Some((launch, receive)) = &self.starting {
            match receive.try_recv() {
                Ok(Ok(mut client)) => {
                    if let Some(path) = &self.path {
                        client.open(path, &self.buffer.text().to_string());
                    }
                    self.server = Some((launch.clone(), client));
                    self.starting = None;
                    self.unsent = false;
                    self.note = i18n::t("editor.lsp.connected").into();
                    cx.notify();
                }
                Ok(Err(why)) => {
                    self.note = why.into();
                    self.starting = None;
                    cx.notify();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.starting = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.poll_server(cx);
    }

    /// What the server has said since it was last looked at; it is told of the text first.
    fn poll_server(&mut self, cx: &mut Context<Self>) {
        let Some((_, client)) = &mut self.server else { return };
        if self.unsent {
            if let Some(path) = &self.path {
                client.change(path, &self.buffer.text().to_string());
            }
            self.unsent = false;
        }
        let mut go: Option<Place> = None;
        for event in client.poll() {
            match event {
                Event::Diagnostics { path, items } if self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &path)) => self.problems = items,
                Event::Definition { id, places } if self.asked.0 == Some(id) => {
                    self.asked.0 = None;
                    match places.into_iter().next() {
                        Some(place) => go = Some(place),
                        None => self.note = i18n::t("editor.lsp.no_definition").into(),
                    }
                }
                Event::References { id, places } if self.asked.1 == Some(id) => {
                    self.asked.1 = None;
                    let list: Vec<String> = places.iter().take(4).map(|p| format!("{}:{}", p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), p.line + 1)).collect();
                    self.note = i18n::tr!("editor.lsp.references", n = places.len(), v = list.join(", "), v2 = if places.len() > 4 { " …" } else { "" }).into();
                }
                Event::Hover { id, text } if self.asked.2 == Some(id) => {
                    self.asked.2 = None;
                    let line = text.lines().find(|l| !l.trim().is_empty() && !l.starts_with("```")).unwrap_or(i18n::t("editor.lsp.no_docs"));
                    self.note = line.chars().take(160).collect::<String>().into();
                }
                event @ (Event::Completion { .. } | Event::Resolved { .. } | Event::Signature { .. }) => {
                    self.completion_event(event, cx);
                    continue;
                }
                Event::Failed { message, .. } => self.note = i18n::tr!("editor.lsp.failed", message = message).into(),
                Event::Exited => self.note = i18n::t("editor.lsp.exited").into(),
                _ => continue,
            }
            cx.notify();
        }
        if let Some(place) = go {
            self.jump(place, cx);
        }
    }

    /// Goes to a place the server named, in this file or another, remembering where it came from.
    fn jump(&mut self, place: Place, cx: &mut Context<Self>) {
        if let Some(path) = &self.path {
            self.trail.push((path.clone(), self.head));
            if self.trail.len() > 50 {
                self.trail.remove(0);
            }
        }
        if !self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &place.path)) {
            self.load(place.path.clone(), cx);
        }
        let line = (place.line as usize).min(self.text().len_lines().saturating_sub(1));
        let col = pado_lsp::char_col(&self.line_text(line), place.col);
        self.goal_col = None;
        self.move_to(self.offset(line, col), false, cx);
        // Not at the very edge of the window.
        self.scroll = (self.folds.row_of(line) as f32 - (self.rows as f32 / 3.).floor()).max(0.);
        self.note = format!("{}:{}", place.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), line + 1).into();
        cx.notify();
    }

    /// The cursor as the server counts it: line, and column in UTF-16 units.
    fn cursor_for_server(&self) -> (u32, u32) {
        let (line, col) = self.position(self.head);
        (line as u32, pado_lsp::utf16_col(&self.line_text(line), col))
    }

    fn text(&self) -> &Rope {
        self.buffer.text()
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// The line's length in chars, without its line break.
    fn line_len(&self, line: usize) -> usize {
        let l = self.text().line(line);
        let mut n = l.len_chars();
        while n > 0 && matches!(l.char(n - 1), '\n' | '\r') {
            n -= 1;
        }
        n
    }

    /// The whole line: no line break, and a tab as one space so byte positions stay the same.
    fn line_text(&self, line: usize) -> String {
        self.text().line(line).chars().take(self.line_len(line)).map(|c| if c == '\t' { ' ' } else { c }).collect()
    }

    fn position(&self, offset: usize) -> (usize, usize) {
        let line = self.text().char_to_line(offset);
        (line, (offset - self.text().line_to_char(line)).min(self.line_len(line)))
    }

    fn offset(&self, line: usize, col: usize) -> usize {
        self.text().line_to_char(line) + col.min(self.line_len(line))
    }

    /// One step left or right; a "\r\n" counts as one.
    fn before(&self, offset: usize) -> usize {
        let o = offset.saturating_sub(1);
        if o > 0 && self.text().char(o) == '\n' && self.text().char(o - 1) == '\r' { o - 1 } else { o }
    }

    fn after(&self, offset: usize) -> usize {
        let len = self.text().len_chars();
        if offset + 1 < len && self.text().char(offset) == '\r' && self.text().char(offset + 1) == '\n' { offset + 2 } else { (offset + 1).min(len) }
    }

    /// Every cursor, the main one last.
    fn sels(&self) -> Vec<Sel> {
        let mut all = self.more.clone();
        all.push(Sel { anchor: self.anchor, head: self.head });
        all
    }

    /// Takes these as the cursors; the one whose head is nearest `main` is the main one.
    fn set_sels(&mut self, sels: Vec<Sel>, main: usize) {
        self.invalidate_ai();
        let mut sels = cursors::normalize(sels);
        let Some(at) = sels.iter().enumerate().min_by_key(|(_, s)| s.head.abs_diff(main)).map(|(i, _)| i) else { return };
        let primary = sels.remove(at);
        (self.anchor, self.head) = (primary.anchor, primary.head);
        self.more = sels;
    }

    /// Moves every cursor to where `to` says; with `select` the anchors stay.
    fn move_all(&mut self, select: bool, to: impl Fn(&Self, &Sel) -> usize, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        let len = self.text().len_chars();
        let moved: Vec<Sel> = self.sels().iter().map(|s| { let head = to(self, s).min(len); Sel { anchor: if select { s.anchor } else { head }, head } }).collect();
        let main = moved.last().map_or(0, |s| s.head);
        self.set_sels(moved, main);
        self.goal_col = None;
        self.reveal();
        cx.notify();
    }

    /// Changes the text at every cursor: `what` says which chars each one replaces, and with what.
    fn edit_all(&mut self, what: impl Fn(&Self, &Sel) -> (Range<usize>, String), cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        let sels = cursors::normalize(self.sels());
        let main = sels.iter().position(|s| s.head == self.head).unwrap_or(sels.len().saturating_sub(1));
        let edits: Vec<(Range<usize>, String)> = sels.iter().map(|s| what(self, s)).collect();
        let done = self.buffer.edit_many(&edits);
        self.settle(done, main, cx);
    }

    /// The text changed: the syntax tree is told where, and a cursor goes to the end of each place.
    fn settle(&mut self, done: Done, main: usize, cx: &mut Context<Self>) {
        self.invalidate_ai();
        self.snippet_edited(&done);
        if self.text().len_bytes() > pado_editor::syntax::MAX_BYTES { self.syntax = None; }
        if let Some(syntax) = &mut self.syntax {
            if self.buffer.text().len_bytes() > ASYNC_SYNTAX_BYTES { syntax.moved(&done.edits) } else { syntax.edited_many(&done.edits, self.buffer.text()) }
        }
        self.folds.edited(&done.edits, self.buffer.text());
        if let Some(other) = self.split.other_on(self.path.as_deref()) { other.folds.edited(&done.edits, self.buffer.text()); }
        self.unsent = true;
        if let Some(at) = done.cursors.get(main.min(done.cursors.len().saturating_sub(1))).copied() {
            self.set_sels(done.cursors.iter().map(|c| Sel::caret(*c)).collect(), at);
        }
        self.marked = None;
        self.goal_col = None;
        self.reveal();
        cx.notify();
    }

    /// Does something to whole lines (move, copy, delete) at every cursor.
    fn lines(&mut self, outcome: Option<Outcome>, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        let Some((edits, sels)) = outcome else { return };
        let done = self.buffer.edit_many(&edits);
        if self.text().len_bytes() > pado_editor::syntax::MAX_BYTES { self.syntax = None; }
        if let Some(syntax) = &mut self.syntax {
            if self.buffer.text().len_bytes() > ASYNC_SYNTAX_BYTES { syntax.moved(&done.edits) } else { syntax.edited_many(&done.edits, self.buffer.text()) }
        }
        self.folds.edited(&done.edits, self.buffer.text());
        if let Some(other) = self.split.other_on(self.path.as_deref()) { other.folds.edited(&done.edits, self.buffer.text()); }
        self.unsent = true;
        let main = sels.last().map_or(0, |s| s.head);
        self.set_sels(sels, main);
        (self.marked, self.goal_col) = (None, None);
        self.reveal();
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, select: bool, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        self.invalidate_ai();
        self.more.clear();
        self.head = offset.min(self.text().len_chars());
        if !select {
            self.anchor = self.head;
        }
        self.reveal();
        cx.notify();
    }

    fn vertical(&mut self, by: isize, select: bool, cx: &mut Context<Self>) {
        // Several cursors each keep their own column as far as the line reaches.
        if !self.more.is_empty() {
            return self.move_all(select, |ed, s| { let (line, col) = ed.position(s.head); ed.offset(ed.line_by_rows(line, by), col) }, cx);
        }
        let (line, col) = self.position(self.head);
        let col = *self.goal_col.get_or_insert(col);
        let target = self.line_by_rows(line, by);
        self.move_to(self.offset(target, col), select, cx);
        self.goal_col = Some(col);
    }

    /// The line `by` rows above or below `line`, folded lines counting as none.
    fn line_by_rows(&self, line: usize, by: isize) -> usize {
        let lines = self.text().len_lines();
        let last = self.folds.rows(lines).saturating_sub(1) as isize;
        self.folds.line_of((self.folds.row_of(line) as isize + by).clamp(0, last) as usize, lines)
    }

    /// How many rows the file takes, with what is folded.
    fn rows_total(&self) -> usize {
        self.folds.rows(self.text().len_lines())
    }

    /// Scrolls so the cursor's line is shown, unfolding what it went into.
    fn reveal(&mut self) {
        for s in self.sels() {
            let line = self.text().char_to_line(s.head);
            self.folds.reveal(line);
        }
        let line = self.folds.row_of(self.text().char_to_line(self.head)) as f32;
        let rows = self.rows.max(1) as f32;
        if line < self.scroll {
            self.scroll = line;
        } else if line >= self.scroll + rows {
            self.scroll = line - rows + 1.;
        }
    }

    /// Replaces one stretch of text; the other cursors are let go (what an input method writes
    /// goes to one place).
    fn edit(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        self.more.clear();
        let done = self.buffer.edit_many(&[(range, new.to_string())]);
        self.settle(done, 0, cx);
    }

    /// Types `new` at every cursor, over what each has selected.
    fn insert(&mut self, new: &str, cx: &mut Context<Self>) {
        if let Some(prompt) = self.workspace_input_mut() {
            prompt.replace(None, new, None, false);
            return cx.notify();
        }
        // Typing what the suggestion on screen says goes on with the rest of it, unasked.
        let rest = self.suggestion.as_ref().filter(|s| !s.editing && s.target.is_none() && self.more.is_empty() && self.ai_stamp().as_ref() == Some(&s.stamp)).and_then(|s| Some((ai::inline::continued(&s.replacement, new)?, s.provider.clone())));
        self.edit_all(|_, s| (s.range(), new.to_string()), cx);
        if let Some((replacement, provider)) = rest && let Some(stamp) = self.ai_stamp() {
            self.ai_requested = Some(stamp.clone());
            self.suggestion = Some(ai::Suggestion { stamp, replacement, editing: false, target: None, provider });
        }
        // The list narrows, opens or closes with what was typed.
        self.completion_typed(new, cx);
    }

    fn selected_text(&self) -> Option<String> {
        let r = self.selection();
        (!r.is_empty()).then(|| self.text().slice(r).to_string())
    }

    fn to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.text().char_to_utf16_cu(r.start)..self.text().char_to_utf16_cu(r.end)
    }

    fn from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let max = self.text().len_utf16_cu();
        self.text().utf16_cu_to_char(r.start.min(max))..self.text().utf16_cu_to_char(r.end.min(max))
    }

    fn offset_at(&self, p: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds else { return 0 };
        let row = ((p.y - bounds.top()) / self.line_height).floor().max(0.);
        let line = self.folds.line_of((self.scroll.floor() + row) as usize, self.text().len_lines());
        let Some((_, shaped)) = self.shown.iter().find(|(l, _)| *l == line) else { return self.offset(line, usize::MAX) };
        let byte = shaped.closest_index_for_x(p.x - bounds.left() - px(gutter()));
        let col = drawn_line(self.text(), line).char_indices().take_while(|(i, _)| *i < byte).count();
        self.offset(line, col)
    }

    // Actions.
    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let dirty = self.tabs.paths().iter().find(|p| {
            if self.path.as_ref()==Some(*p) { self.buffer.dirty() } else { self.parked.get(*p).is_some_and(|d| d.buffer.dirty()) }
        }).cloned();
        if let Some(path) = dirty {
            self.armed = Some(path);
            self.note = i18n::t("editor.close.unsaved").into();
            cx.notify();
            false
        } else { self.flush_layout(); true }
    }
    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.can_close(cx) { window.remove_window(); }
    }
    fn tick_git(&mut self, cx: &mut Context<Self>) {
        if let Some((epoch, job)) = &self.git_job {
            match job.try_recv() {
                Ok(info) => {
                    let epoch = *epoch;
                    self.git_job = None;
                    if self.document_epoch == epoch && self.path.as_ref() == Some(&info.path) && self.buffer.revision() == info.epoch && self.position(self.head).0 == info.line { self.git_info = Some(info); }
                    cx.notify();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.git_job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.git_job.is_none() && self.ai_changed.elapsed() >= Duration::from_millis(350) && self.text().len_bytes() <= 1024*1024
            && let Some(path) = &self.path {
            let stamp = (path.clone(), self.buffer.revision(), self.position(self.head).0);
            if self.git_requested.as_ref() != Some(&stamp) {
                let (path, epoch, line) = stamp.clone();
                let text = self.text().to_string();
                let (send, receive) = std::sync::mpsc::channel();
                std::thread::spawn(move || { let _ = send.send(git_info::inspect(path, epoch, line, text)); });
                self.git_job = Some((self.document_epoch, receive));
                self.git_requested = Some(stamp);
            }
        }
        if let Some((path, job)) = &self.patch_job {
            match job.try_recv() {
                Ok(result) => {
                    if self.path.as_ref() == Some(path) { self.history_patch = Some(result.unwrap_or_else(|e| e)); }
                    self.patch_job = None;
                    cx.notify();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.patch_job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }
    fn file_history(&mut self, _: &FileHistory, _: &mut Window, cx: &mut Context<Self>) {
        self.history_open = !self.history_open;
        self.history_patch = None;
        self.git_requested = None;
        cx.notify();
    }
    fn show_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        if self.patch_job.is_some() { return; }
        let Some(path) = self.path.clone() else { return };
        let file = path.clone();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = send.send(git_info::patch(&file, &sha)); });
        self.history_patch = Some(i18n::t("editor.history.loading").into());
        self.patch_job = Some((path, receive));
        cx.notify();
    }
    fn invalidate_ai(&mut self) {
        self.ai_epoch = self.ai_epoch.wrapping_add(1);
        self.ai_changed = Instant::now();
        if self.ai_keys.len() >= 6 {
            self.ai_keys.remove(0);
        }
        self.ai_keys.push(self.ai_changed);
        // A line completion under way is for a cursor that is gone: it is given up on at once,
        // and the next one need not wait for it. An edit by instruction still comes.
        if let Some(cancel) = self.ai_cancel.take() {
            cancel.cancel();
            self.ai_job = None;
        }
        self.suggestion = None;
        // The status line's word about the suggestion goes with it.
        if self.note.starts_with(&format!("{} ·", i18n::t("editor.ai.prefix"))) {
            self.note = "".into();
        }
    }
    fn ai_stamp(&self) -> Option<ai::Stamp> {
        Some(ai::Stamp { path: self.path.clone()?, revision: self.ai_epoch, range: self.selection() })
    }
    /// Whether the cursor is inside a comment or a string, where no suggestion is asked for.
    fn quiet_here(&self) -> bool {
        let text = self.text();
        let at = self.head.min(text.len_chars());
        let line = text.char_to_line(at);
        let before = text.slice(text.line_to_char(line)..at).to_string();
        let ext = self.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        ai::inline::quiet_here(&before, &ext)
    }
    /// The status line's word for a suggestion on screen: the keys, who gave it, and how often.
    fn suggestion_note(s: &ai::Suggestion, text: &Rope) -> String {
        if s.editing {
            return i18n::t("editor.ai.editing_note").into();
        }
        let counts = ai::provider::stats::get(&s.provider);
        let jump = s.target.as_ref().map(|t| {
            let line = text.char_to_line(t.start.min(text.len_chars())) + ai::inline::first_changed_line(&text.slice(t.start.min(text.len_chars())..t.end.min(text.len_chars())).to_string(), &s.replacement);
            i18n::tr!("editor.ai.jump", v = line + 1)
        });
        let keys = if s.target.is_some() { i18n::t("editor.ai.keys_jump") } else { i18n::t("editor.ai.keys") };
        i18n::tr!("editor.ai.note", v = jump.unwrap_or_default(), keys = keys, provider = i18n::core(&s.provider), shown = counts.shown)
    }
    fn start_ai(&mut self, instruction: Option<String>, cx: &mut Context<Self>) {
        if self.ai_job.is_some() { self.note = i18n::t("editor.ai.busy").into(); return cx.notify(); }
        let Some(stamp) = self.ai_stamp() else { return };
        if !self.more.is_empty() || self.marked.is_some() { return; }
        if !ai::configured(instruction.is_some()) {
            self.note = i18n::t("editor.ai.no_provider").into(); return cx.notify();
        }
        // A file the settings leave out of tab completion is not asked about at all.
        if instruction.is_none() && ai::excluded(&self.tree.as_ref().and_then(|t| stamp.path.strip_prefix(t.root()).ok()).unwrap_or(&stamp.path).to_string_lossy()) {
            return;
        }
        let text = self.text();
        let range = stamp.range.clone();
        if range.len() > 16_000 { self.note = i18n::t("editor.ai.too_long").into(); return cx.notify(); }
        let prefix = text.slice(range.start.saturating_sub(6000)..range.start).to_string();
        let selected = text.slice(range.clone()).to_string();
        let suffix = text.slice(range.end..(range.end+2000).min(text.len_chars())).to_string();
        // The whole text and the cursor's line, for what the folder's index picks to go with a
        // line completion.
        let whole = (instruction.is_none() && text.len_bytes() <= 400_000).then(|| (text.to_string(), text.char_to_line(range.start.min(text.len_chars()))));
        // Several lines are asked for only where a body is about to be written: nothing chosen,
        // and the cursor on a line that holds nothing yet.
        let lines = if instruction.is_none() && range.is_empty() && text.line(text.char_to_line(range.start.min(text.len_chars()))).chars().all(char::is_whitespace) { ai::MULTI_LINES } else { 1 };
        self.ai_requested = Some(stamp.clone());
        // What was changed in this file since the last request, for the index to remember.
        let edit = whole.as_ref().and_then(|(now, _)| self.ai_seen.as_ref().filter(|(path, _)| *path == stamp.path).and_then(|(_, was)| ai::changed_lines(was, now)));
        if let Some((now, _)) = &whole {
            self.ai_seen = Some((stamp.path.clone(), now.clone()));
        }
        self.suggestion = None;
        // Other open files with unsaved text go to the index too (the first four of them), so
        // what they define is seen as it is in the editor. Those given before and saved or
        // closed since are given back to what the folder holds.
        let mut others: Vec<(PathBuf, Option<String>)> = vec![];
        if instruction.is_none() {
            others = self.parked.iter().filter(|(path, doc)| **path != stamp.path && doc.buffer.dirty() && doc.buffer.text().len_bytes() <= 400_000).take(4).map(|(path, doc)| (path.clone(), Some(doc.buffer.text().to_string()))).collect();
            let held: Vec<PathBuf> = others.iter().map(|(path, _)| path.clone()).collect();
            others.extend(self.ai_held.iter().filter(|path| !held.contains(path)).map(|path| (path.clone(), None)));
            self.ai_held = held;
        }
        let editing_request = instruction.is_some();
        let cancel = ai::provider::CancelToken::default();
        if !editing_request {
            self.ai_cancel = Some(cancel.clone());
        }
        // The file as the folder names it, for the formats that show it, and whether it may go
        // off this computer (looked at off the window's thread, with the whole text).
        let shown_path = self.tree.as_ref().and_then(|t| stamp.path.strip_prefix(t.root()).ok()).unwrap_or(stamp.path.file_name().map(std::path::Path::new).unwrap_or(&stamp.path)).to_string_lossy().replace('\\', "/");
        let (send, receive) = std::sync::mpsc::channel();
        // A line completion also shows the model what the folder's index picks for this cursor:
        // the definitions of the names around it, similar code. Read off the window's thread.
        let index = self.workspace.as_ref().map(|w| w.index.clone());
        let root = self.tree.as_ref().map(|t| t.root().to_path_buf());
        let sensitive_text = whole.as_ref().map(|(whole, _)| whole.clone());
        let around = whole.zip(index.zip(root)).map(|((whole, line), (index, root))| (index, root, stamp.path.clone(), whole, line, edit, others));
        std::thread::spawn(move || {
            if let Some(instruction) = instruction {
                let _ = send.send(ai::request_edit(stamp, prefix, selected, suffix, instruction));
                return;
            }
            // The user may have typed on while the index was asked: then nothing is sent.
            let extra = around.map(|(index, root, path, whole, line, edit, others)| ai::project_context(&index, &root, &path, &whole, line, edit, others)).unwrap_or_default();
            // A file too large to look at whole is looked at where the cursor is.
            let sensitive = ai::sensitive(&shown_path, &sensitive_text.unwrap_or_else(|| format!("{prefix}{suffix}")));
            let req = ai::provider::CompletionReq { path: shown_path, prefix, suffix, extra, lines, sensitive };
            let _ = send.send(ai::complete(stamp, req, &cancel));
        });
        self.ai_job = Some(receive);
        // Said only for an edit the user asked for. A line completion is asked for at every
        // pause in typing: saying so each time made the status line flicker.
        if editing_request {
            self.note = i18n::t("editor.ai.requesting").into();
        } else if self.note.starts_with(&format!("{} ·", i18n::t("editor.ai.prefix"))) {
            self.note = "".into();
        }
        cx.notify();
    }
    fn show_completions(&mut self, _: &ShowCompletions, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_input().is_some() { return; }
        self.completion_invoke(cx);
    }
    fn request_completion(&mut self, _: &RequestCompletion, _: &mut Window, cx: &mut Context<Self>) {
        if self.ai_prompt.is_none() && self.selection().is_empty() { self.start_ai(None, cx); }
    }
    fn inline_edit(&mut self, _: &InlineEdit, _: &mut Window, cx: &mut Context<Self>) {
        if self.path.is_none() { return; }
        if !ai::configured(true) { self.note = i18n::t("editor.ai.no_edit_provider").into(); return cx.notify(); }
        self.invalidate_ai();
        self.ai_prompt = Some(ai::Prompt::default());
        cx.notify();
    }
    fn accept_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.suggestion.take() else { return false };
        if self.ai_stamp().as_ref() != Some(&s.stamp) { return false; }
        if !s.editing {
            ai::provider::stats::accepted(&s.provider);
        }
        self.buffer.break_undo_group();
        let replacement = if self.crlf { s.replacement.replace("\r\n", "\n").replace('\n', "\r\n") } else { s.replacement };
        let len = self.text().len_chars();
        let range = s.target.map(|t| t.start.min(len)..t.end.min(len)).unwrap_or(s.stamp.range);
        self.edit(range, &replacement, cx);
        self.buffer.break_undo_group();
        // Taken as it came: no new request for the cursor it leaves.
        self.ai_requested = self.ai_stamp();
        self.note = i18n::t("editor.ai.applied").into();
        true
    }
    /// Takes the first `take` bytes of the suggestion on screen and keeps the rest showing after
    /// them. False when there is no suggestion to take from (a rewrite is taken only whole).
    fn accept_part(&mut self, take: impl Fn(&str) -> usize, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.suggestion.as_ref().filter(|s| !s.editing && s.target.is_none() && self.ai_stamp().as_ref() == Some(&s.stamp)) else { return false };
        let (typed, _, rest) = ai::inline::take(&s.replacement, take(&s.replacement), self.crlf);
        if rest.is_empty() {
            return self.accept_suggestion(cx);
        }
        let (provider, at) = (s.provider.clone(), s.stamp.range.start);
        self.edit(at..at, &typed, cx);
        let Some(stamp) = self.ai_stamp() else { return true };
        self.ai_requested = Some(stamp.clone());
        self.suggestion = Some(ai::Suggestion { stamp, replacement: rest, editing: false, target: None, provider });
        if let Some(s) = &self.suggestion {
            self.note = Self::suggestion_note(s, self.text()).into();
        }
        true
    }
    fn accept_word(&mut self, _: &AcceptWord, window: &mut Window, cx: &mut Context<Self>) {
        // With no suggestion on screen Ctrl+→ is the usual move by a word.
        if !self.accept_part(ai::inline::next_word, cx) {
            self.word_right(&WordRight, window, cx);
        }
    }
    fn accept_line(&mut self, _: &AcceptLine, _: &mut Window, cx: &mut Context<Self>) {
        self.accept_part(ai::inline::next_line, cx);
    }
    /// "Suggest more": a longer suggestion from the ACP agent chosen in the settings. Its program
    /// is started at the first press and kept for the next ones.
    fn suggest_longer(&mut self, _: &SuggestLonger, _: &mut Window, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() || !self.selection().is_empty() || self.ai_longer_job.is_some() { return; }
        let Some(stamp) = self.ai_stamp() else { return };
        let Some(w) = self.workspace.as_ref() else { return };
        let (kind, label, exe, args, cwd) = match w.longer_agent() {
            Ok(found) => found,
            Err(why) => { self.note = why.into(); return cx.notify(); }
        };
        let text = self.text();
        let at = stamp.range.start;
        let prefix = text.slice(at.saturating_sub(6000)..at).to_string();
        let suffix = text.slice(at..(at + 2000).min(text.len_chars())).to_string();
        let shown_path = self.tree.as_ref().and_then(|t| stamp.path.strip_prefix(t.root()).ok()).unwrap_or(stamp.path.file_name().map(std::path::Path::new).unwrap_or(&stamp.path)).to_string_lossy().replace('\\', "/");
        // The agent is off this computer as far as the code is concerned.
        if text.len_bytes() > 400_000 || ai::sensitive(&shown_path, &text.to_string()) {
            self.note = i18n::t("editor.ai.sensitive").into();
            return cx.notify();
        }
        if self.ai_longer.as_ref().is_none_or(|a| !a.alive() || a.kind != kind) {
            self.ai_longer = Some(ai::agent::Agent::start(kind, label, exe, args, cwd));
        }
        let Some(agent) = &self.ai_longer else { return };
        let job = agent.ask(ai::agent::prompt(&shown_path, &prefix, &suffix));
        // What was on screen or on its way gives place to the longer one.
        if let Some(cancel) = self.ai_cancel.take() {
            cancel.cancel();
            self.ai_job = None;
        }
        self.suggestion = None;
        self.ai_requested = Some(stamp.clone());
        self.ai_longer_job = Some((stamp, suffix, job));
        self.note = i18n::tr!("editor.ai.longer_asking", label = agent.label).into();
        cx.notify();
    }
    fn tick_longer(&mut self, cx: &mut Context<Self>) {
        let Some((stamp, suffix, job)) = &self.ai_longer_job else { return };
        let answer = match job.try_recv() {
            Ok(answer) => answer,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(i18n::t("editor.ai.agent_ended").into()),
        };
        let (stamp, suffix) = (stamp.clone(), suffix.clone());
        self.ai_longer_job = None;
        let label = ai::provider::stats::LONGER;
        match answer {
            Ok(text) if self.ai_stamp().as_ref() == Some(&stamp) => {
                let code = ai::agent::code_of(&text);
                // The last line is kept from repeating what already follows the cursor.
                let overlap = (1..=code.len().min(suffix.len())).rev().find(|n| code.is_char_boundary(code.len() - n) && suffix.is_char_boundary(*n) && code[code.len() - n..] == suffix[..*n]).unwrap_or(0);
                let code = code[..code.len() - overlap].to_string();
                if code.trim().is_empty() {
                    self.note = i18n::t("editor.ai.agent_nothing").into();
                } else {
                    ai::provider::stats::shown(label);
                    let s = ai::Suggestion { stamp, replacement: code, editing: false, target: None, provider: label.into() };
                    self.note = Self::suggestion_note(&s, self.text()).into();
                    self.suggestion = Some(s);
                }
            }
            Ok(_) => {}
            Err(why) => self.note = why.chars().take(200).collect::<String>().into(),
        }
        cx.notify();
    }
    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.backspace(); return cx.notify(); }
        self.edit_all(|ed, s| (if s.is_empty() { ed.before(s.head)..s.head } else { s.range() }, String::new()), cx);
        self.completion_deleted(cx);
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.delete(); return cx.notify(); }
        self.edit_all(|ed, s| (if s.is_empty() { s.head..ed.after(s.head) } else { s.range() }, String::new()), cx);
        self.completion_deleted(cx);
    }
    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_submit(cx) { return; }
        if let Some(prompt) = self.ai_prompt.take() {
            if !prompt.text.trim().is_empty() { self.start_ai(Some(prompt.text), cx); }
            return cx.notify();
        }
        if self.workspace_input_mut().is_some() || self.ai_prompt.is_some() {
            return self.insert(if self.crlf { "\r\n" } else { "\n" }, cx);
        }
        // The list's choice, while it is up (`completion::enter_takes_list`).
        if completion::enter_takes_list(self.completion_shown()) && self.completion_accept(cx) {
            return;
        }
        // Each new line keeps its line's indentation, one step in after an opening bracket
        // (`pado_editor::edit::enter`).
        let prefs = theme::editor_prefs();
        let unit = if prefs.insert_spaces { " ".repeat(prefs.tab_size as usize) } else { "\t".to_string() };
        let newline = if self.crlf { "\r\n" } else { "\n" };
        let python = self.path.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e == "py" || e == "pyi"));
        let sels = cursors::normalize(self.sels());
        let main = sels.iter().position(|s| s.head == self.head).unwrap_or(sels.len().saturating_sub(1));
        let text = self.text();
        let mut back = vec![];
        let edits: Vec<(Range<usize>, String)> = sels.iter().map(|s| {
            let r = s.range();
            let (first, last) = (text.char_to_line(r.start), text.char_to_line(r.end));
            let before = text.slice(text.line_to_char(first)..r.start).to_string();
            let after = text.slice(r.end..text.line_to_char(last) + text.line(last).len_chars()).to_string();
            let (new, at) = pado_editor::edit::enter(&before, after.trim_end_matches(['\r', '\n']), &unit, newline, python);
            back.push(new.chars().count() - at);
            (r, new)
        }).collect();
        let mut done = self.buffer.edit_many(&edits);
        // The cursor goes where the edit says, not always to the end of what went in.
        for (cursor, back) in done.cursors.iter_mut().zip(&back) {
            *cursor -= back;
        }
        self.settle(done, main, cx);
    }
    /// Moves the cursor to the bracket that goes with the one beside it.
    fn go_to_bracket(&mut self, _: &GoToBracket, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_input_mut().is_some() || self.ai_prompt.is_some() { return; }
        match pado_editor::edit::matching_bracket(self.text(), self.head) {
            Some((_, partner)) => {
                self.set_sels(vec![Sel::caret(partner)], partner);
                self.goal_col = None;
                self.reveal();
            }
            None => self.note = i18n::t("editor.bracket.none").into(),
        }
        cx.notify();
    }
    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) { self.insert("\n",cx); }
    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_some_and(|w| w.typing) { return; }
        // The list's choice, then a suggestion, a snippet's next place, a snippet's prefix, else
        // indentation (`completion::tab_key`; the rest of the order is `snippet_tab`'s).
        if completion::tab_key(self.completion_shown(), false, false, false) == completion::TabKey::List && self.completion_accept(cx) {
            return;
        }
        self.snippet_tab(cx);
    }
    fn snippet_back_action(&mut self, _: &SnippetBack, _: &mut Window, cx: &mut Context<Self>) {
        self.snippet_back(cx);
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(false, false); return cx.notify(); }
        self.move_all(false, |ed, s| if s.is_empty() { ed.before(s.head) } else { s.range().start }, cx);
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(true, false); return cx.notify(); }
        self.move_all(false, |ed, s| if s.is_empty() { ed.after(s.head) } else { s.range().end }, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(false, true); return cx.notify(); }
        self.move_all(true, |ed, s| ed.before(s.head), cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(true, true); return cx.notify(); }
        self.move_all(true, |ed, s| ed.after(s.head), cx);
    }
    /// Ctrl+← and Ctrl+→ (with Shift, selecting): by words, as `cursors::word_left` says. In a
    /// box the keys are going to, a char at a time.
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(false, false); return cx.notify(); }
        self.move_all(false, |ed, s| cursors::word_left(ed.text(), s.head), cx);
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(true, false); return cx.notify(); }
        self.move_all(false, |ed, s| cursors::word_right(ed.text(), s.head), cx);
    }
    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(false, true); return cx.notify(); }
        self.move_all(true, |ed, s| cursors::word_left(ed.text(), s.head), cx);
    }
    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.move_cursor(true, true); return cx.notify(); }
        self.move_all(true, |ed, s| cursors::word_right(ed.text(), s.head), cx);
    }
    /// Ctrl+Backspace and Ctrl+Delete: the word before or after each cursor goes, or what it has
    /// selected.
    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.backspace(); return cx.notify(); }
        self.edit_all(|ed, s| (if s.is_empty() { cursors::word_left(ed.text(), s.head)..s.head } else { s.range() }, String::new()), cx);
        self.completion_deleted(cx);
    }
    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.delete(); return cx.notify(); }
        self.edit_all(|ed, s| (if s.is_empty() { s.head..cursors::word_right(ed.text(), s.head) } else { s.range() }, String::new()), cx);
        self.completion_deleted(cx);
    }
    /// Ctrl+/ in the code: the lines the cursors are on become line comments, or stop being ones,
    /// with the mark the file's kind uses (`pado_editor::comment`).
    fn toggle_comment(&mut self, _: &ToggleComment, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_input_mut().is_some() { return; }
        // With no file open there is nothing to comment: Ctrl+/ is the model sheet, as the empty
        // editor says.
        if self.path.is_none() { return self.toggle_model_picker(&ToggleModelPicker, window, cx); }
        let name = self.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(mark) = pado_editor::comment::line_comment_for(&name) else {
            self.note = i18n::t("editor.comment.none").into();
            return cx.notify();
        };
        let outcome = pado_editor::comment::toggle(self.text(), &self.sels(), mark);
        if !outcome.0.is_empty() { self.lines(Some(outcome), cx); }
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.completion_step(-1, cx) { return; }
        self.vertical(-1, false, cx);
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.completion_step(1, cx) { return; }
        self.vertical(1, false, cx);
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, cx);
    }
    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        if self.completion_step(-(completion::ROWS as isize - 1), cx) { return; }
        self.vertical(-(self.rows.max(2) as isize - 1), false, cx);
    }
    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        if self.completion_step(completion::ROWS as isize - 1, cx) { return; }
        self.vertical(self.rows.max(2) as isize - 1, false, cx);
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(false, |ed, s| ed.offset(ed.position(s.head).0, 0), cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(false, |ed, s| ed.offset(ed.position(s.head).0, usize::MAX), cx);
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(true, |ed, s| ed.offset(ed.position(s.head).0, 0), cx);
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(true, |ed, s| ed.offset(ed.position(s.head).0, usize::MAX), cx);
    }
    /// The start and the end of the whole file (Ctrl+Home, Ctrl+End), moving or selecting.
    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(false, |_, _| 0, cx);
    }
    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(false, |ed, _| ed.text().len_chars(), cx);
    }
    fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(true, |_, _| 0, cx);
    }
    fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_all(true, |ed, _| ed.text().len_chars(), cx);
    }
    fn move_line_up(&mut self, _: &MoveLineUp, _: &mut Window, cx: &mut Context<Self>) {
        let outcome = cursors::move_lines(self.text(), &self.sels(), true);
        self.lines(outcome, cx);
    }
    fn move_line_down(&mut self, _: &MoveLineDown, _: &mut Window, cx: &mut Context<Self>) {
        let outcome = cursors::move_lines(self.text(), &self.sels(), false);
        self.lines(outcome, cx);
    }
    fn copy_line_down(&mut self, _: &CopyLineDown, _: &mut Window, cx: &mut Context<Self>) {
        let outcome = cursors::duplicate_lines(self.text(), &self.sels());
        self.lines(Some(outcome), cx);
    }
    fn delete_line(&mut self, _: &DeleteLine, _: &mut Window, cx: &mut Context<Self>) {
        let outcome = cursors::delete_lines(self.text(), &self.sels());
        self.lines(Some(outcome), cx);
    }
    fn cursor_above(&mut self, _: &CursorAbove, _: &mut Window, cx: &mut Context<Self>) {
        self.more_cursors(cursors::add_on_next_line(self.text(), &self.sels(), false), false, cx);
    }
    fn cursor_below(&mut self, _: &CursorBelow, _: &mut Window, cx: &mut Context<Self>) {
        self.more_cursors(cursors::add_on_next_line(self.text(), &self.sels(), true), true, cx);
    }
    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let before = self.sels();
        let Some(now) = cursors::add_next_occurrence(self.text(), &before) else { return };
        // The newest one is the main cursor, so the window follows it.
        let main = now.iter().find(|s| !before.contains(s)).map_or(self.head, |s| s.head);
        self.set_sels(now, main);
        self.note = if self.more.is_empty() { "".into() } else { i18n::tr!("editor.cursors", v = self.more.len() + 1).into() };
        self.reveal();
        cx.notify();
    }
    fn more_cursors(&mut self, sels: Option<Vec<Sel>>, down: bool, cx: &mut Context<Self>) {
        let Some(sels) = sels else { return };
        let main = if down { sels.iter().map(|s| s.head).max() } else { sels.iter().map(|s| s.head).min() }.unwrap_or(self.head);
        self.set_sels(sels, main);
        self.note = i18n::tr!("editor.cursors", v = self.more.len() + 1).into();
        self.reveal();
        cx.notify();
    }
    /// For checking the window without a person at it: runs the steps named in PADO_TEST_STEPS
    /// (comma-separated; `type:text` types) through the same handlers the keys call.
    fn run_steps(&mut self, steps: &str, window: &mut Window, cx: &mut Context<Self>) {
        for (at, step) in steps.split(',').map(str::trim).enumerate() {
            match step {
                // The rest of the steps wait (up to a minute) for the file's language server.
                "wait-server" => {
                    let rest = steps.split(',').skip(at + 1).collect::<Vec<_>>().join(",");
                    cx.spawn_in(window, async move |this, cx| {
                        for _ in 0..600 {
                            cx.background_executor().timer(Duration::from_millis(100)).await;
                            if this.update(cx, |ed, _| ed.server.is_some()).unwrap_or(true) {
                                break;
                            }
                        }
                        let _ = this.update_in(cx, |ed, window, cx| ed.run_steps(&rest, window, cx));
                    })
                    .detach();
                    return;
                }
                "complete" => self.completion_invoke(cx),
                "below" => self.cursor_below(&CursorBelow, window, cx),
                "above" => self.cursor_above(&CursorAbove, window, cx),
                "next" => self.select_next(&SelectNext, window, cx),
                "one" => self.one_cursor(&OneCursor, window, cx),
                "line-up" => self.move_line_up(&MoveLineUp, window, cx),
                "line-down" => self.move_line_down(&MoveLineDown, window, cx),
                "line-copy" => self.copy_line_down(&CopyLineDown, window, cx),
                "line-delete" => self.delete_line(&DeleteLine, window, cx),
                "comment" => self.toggle_comment(&ToggleComment, window, cx),
                "word-left" => self.word_left(&WordLeft, window, cx),
                "word-right" => self.word_right(&WordRight, window, cx),
                "word-delete" => self.delete_word_left(&DeleteWordLeft, window, cx),
                "palette" => self.command_palette(&CommandPalette, window, cx),
                "sample" => self.start_sample(window, cx),
                "fold" => self.fold(&Fold, window, cx),
                "unfold" => self.unfold(&Unfold, window, cx),
                "fold-all" => self.fold_all(&FoldAll, window, cx),
                "split" => self.split_editor(&SplitEditor, window, cx),
                "other-side" => self.change_sides(cx),
                "down" => self.down(&Down, window, cx),
                "end" => self.end(&End, window, cx),
                "backspace" => self.backspace(&Backspace, window, cx),
                "undo" => self.undo(&Undo, window, cx),
                "redo" => self.redo(&Redo, window, cx),
                "next-tab" => self.next_tab(&NextTab, window, cx),
                // Shows what "at work" looks like without starting an agent: a made-up task, marked busy.
                "show-working" => {
                    if let Some(w) = self.workspace.as_mut() {
                        w.tasks.insert(0, serde_json::json!({"id": "show-working", "title": i18n::t("editor.demo.task_title"), "state": {"items": [{"kind": "user", "text": i18n::t("editor.demo.task_text")}]}}));
                        w.selected = Some("show-working".into());
                        w.busy.insert("show-working".into(), String::new());
                        w.open = true;
                        w.view = workspace::View::Tasks;
                    }
                }
                "close-tab" => self.close_active(&CloseTab, window, cx),
                text => {
                    if let Some(text) = text.strip_prefix("type:") {
                        self.insert(text, cx);
                    } else if let Some(query) = text.strip_prefix("find-folder:") {
                        // Searches the whole folder as Ctrl+Shift+F would, and once the results are
                        // in says how long that took (from the box opening, its wait for typing
                        // to stop included) on stderr, for measuring.
                        self.last_find = query.to_string();
                        self.open_text_search(true, window, cx);
                        // Asked now, so the box is not taken for done before it has looked.
                        if let Some(content) = self.finder.as_mut().and_then(|f| f.content.as_mut()) {
                            content.query(query);
                        }
                        let began = std::time::Instant::now();
                        cx.spawn_in(window, async move |this, cx| {
                            for _ in 0..2400 {
                                cx.background_executor().timer(Duration::from_millis(25)).await;
                                let done = this.update(cx, |ed, _| {
                                    let content = ed.finder.as_ref()?.content.as_ref()?;
                                    (!content.waiting()).then(|| (content.results.hits.len(), content.results.skipped, content.results.limited))
                                });
                                match done {
                                    Ok(Some((hits, skipped, limited))) => {
                                        eprintln!("[pado-native] find-folder: {}ms, {hits} hits, {skipped} skipped, limited={limited}", began.elapsed().as_millis());
                                        return;
                                    }
                                    Ok(None) => {}
                                    Err(_) => return,
                                }
                            }
                            eprintln!("[pado-native] find-folder: no results after a minute");
                        })
                        .detach();
                    }
                }
            }
        }
    }

    fn one_cursor(&mut self, _: &OneCursor, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_mut().is_some_and(|w| {
            let was_picking = w.picking;
            w.picking = false;
            let was_typing = w.typing;
            w.typing = false;
            if w.ranging.take().is_some() {
                w.input = None;
            }
            was_picking || was_typing
        }) {
            return cx.notify();
        }
        // The list, then the help with the arguments, before the suggestion (`completion::esc_key`).
        if self.completion_escape() {
            return cx.notify();
        }
        if self.ai_prompt.take().is_some() || self.suggestion.is_some() || self.ai_job.is_some() || self.ai_longer_job.is_some() {
            if let Some(s) = self.suggestion.as_ref().filter(|s| !s.editing) {
                ai::provider::stats::rejected(&s.provider);
            }
            self.ai_longer_job = None;
            self.invalidate_ai(); self.ai_requested = self.ai_stamp();
            self.note = i18n::t("editor.ai.cancelled").into(); return cx.notify();
        }
        if self.snippet_end() {
            return cx.notify();
        }
        if !self.more.is_empty() {
            self.more.clear();
            self.note = "".into();
        } else {
            self.anchor = self.head;
        }
        cx.notify();
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { p.selection = 0..p.text.encode_utf16().count(); return cx.notify(); }
        self.invalidate_ai();
        self.more.clear();
        self.anchor = 0;
        self.head = self.text().len_chars();
        cx.notify();
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input() { cx.write_to_clipboard(ClipboardItem::new_string(p.read(p.selection.clone()))); return; }
        if let Some(t) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
    }
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.workspace_input_mut() { cx.write_to_clipboard(ClipboardItem::new_string(p.read(p.selection.clone()))); p.replace(None, "", None, false); return cx.notify(); }
        if let Some(t) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
            self.insert("", cx);
        }
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.insert(&t, cx);
        }
    }
    fn go_to_definition(&mut self, _: &GoToDefinition, _: &mut Window, cx: &mut Context<Self>) {
        self.ask(0, cx);
    }
    fn find_references(&mut self, _: &FindReferences, _: &mut Window, cx: &mut Context<Self>) {
        self.ask(1, cx);
    }
    fn describe(&mut self, _: &Describe, _: &mut Window, cx: &mut Context<Self>) {
        self.ask(2, cx);
    }
    /// Asks the server about the name under the cursor: 0 where it is defined, 1 where it is used, 2 what it is.
    fn ask(&mut self, what: u8, cx: &mut Context<Self>) {
        let (line, col) = self.cursor_for_server();
        let (Some((_, client)), Some(path)) = (&mut self.server, self.path.clone()) else {
            self.note = if self.starting.is_some() { i18n::t("editor.lsp.starting").into() } else { i18n::t("editor.lsp.none").into() };
            return cx.notify();
        };
        // The server must have the text as it is now before it is asked about it.
        if self.unsent {
            client.change(&path, &self.buffer.text().to_string());
            self.unsent = false;
        }
        match what {
            0 => self.asked.0 = Some(client.definition(&path, line, col)),
            1 => self.asked.1 = Some(client.references(&path, line, col)),
            _ => self.asked.2 = Some(client.hover(&path, line, col)),
        }
    }
    fn go_back(&mut self, _: &GoBack, _: &mut Window, cx: &mut Context<Self>) {
        let Some((path, offset)) = self.trail.pop() else { return };
        if !self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, &path)) {
            self.load(path, cx);
        }
        self.move_to(offset, false, cx);
    }
    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(1, window, cx);
    }
    fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(-1, window, cx);
    }
    /// Reads, off the UI thread, what the open file's changed lines are counted from.
    fn request_line_changes(&mut self) {
        let Some(path) = self.path.clone() else { return };
        if self.line_changes.job.is_some() {
            return;
        }
        let change = self.tree.as_ref().and_then(|t| t.change_at(&path));
        if let Some(w) = self.workspace.as_ref() {
            self.line_changes.job = Some((path.clone(), w.change_base(&path, change)));
        }
    }
    /// The gutter's marks: a base that came back, a file not asked about yet, an edit.
    fn tick_line_changes(&mut self, cx: &mut Context<Self>) {
        if let Some((path, receive)) = &self.line_changes.job {
            match receive.try_recv() {
                Ok(base) => {
                    let path = path.clone();
                    self.line_changes.job = None;
                    self.line_changes.set_base(path, base);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.line_changes.job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(path) = self.path.clone() else { return };
        if self.line_changes.job.is_none() && !self.line_changes.read_for(&path) {
            self.request_line_changes();
        }
        let buffer = &self.buffer;
        if self.line_changes.refresh(&path, buffer.revision(), || buffer.text().to_string()) {
            cx.notify();
        }
    }
    /// Alt+F5 and Shift+Alt+F5: to the next or the previous changed line of the file.
    fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let line = self.position(self.head).0;
        if let Some(to) = self.line_changes.next(line, forward) {
            let to = to.min(self.text().len_lines().saturating_sub(1));
            let offset = self.text().line_to_char(to);
            self.move_to(offset, false, cx);
        }
    }
    fn next_change(&mut self, _: &NextChange, _: &mut Window, cx: &mut Context<Self>) {
        self.step_change(true, cx);
    }
    fn prev_change(&mut self, _: &PrevChange, _: &mut Window, cx: &mut Context<Self>) {
        self.step_change(false, cx);
    }
    fn close_active(&mut self, _: &CloseTab, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.tabs.active_index() {
            self.close_tab(index, cx);
        }
    }
    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        cx.notify();
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        if let Some(done) = self.buffer.undo() {
            self.settle(done, usize::MAX, cx);
        }
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.ai_prompt.is_some() { return; }
        if let Some(done) = self.buffer.redo() {
            self.settle(done, usize::MAX, cx);
        }
    }
    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save_file(false, cx);
    }
    /// Writes the file. One that something else wrote since the editor read it is written over
    /// only when `over` says the user chose to: Ctrl+S again doesn't.
    fn save_file(&mut self, over: bool, cx: &mut Context<Self>) {
        let Some(path) = &self.path else {
            self.note = i18n::t("editor.file.none_open").into();
            return cx.notify();
        };
        if !over && disk::changed_since(path, self.on_disk.get(path).copied()) {
            self.overwriting = Some(path.clone());
            self.note = i18n::t("editor.save.changed_outside").into();
            return cx.notify();
        }
        self.overwriting = None;
        // A library procedure's own file: its text is checked and what is there is kept as a
        // version first, and Pado's exported copies follow afterwards (`pado_core::library`).
        let library = self.workspace.as_ref().and_then(|w| pado_core::library::dir(&*w.host).ok());
        // A memory note's own file: one that could not be read back as a note is not written.
        if let Some(notes) = self.workspace.as_ref().and_then(|w| pado_core::memory::dir(&*w.host).ok()) {
            if let Err(error) = pado_core::memory::writing(&notes, path, &self.buffer.text().to_string()) {
                self.note = i18n::tr!("editor.save.failed", error = error).into();
                return cx.notify();
            }
        }
        let procedure = match library.as_ref().map(|root| pado_core::library::writing(root, path, &self.buffer.text().to_string())) {
            Some(Err(error)) => {
                self.note = i18n::tr!("editor.save.failed", error = error).into();
                return cx.notify();
            }
            Some(Ok(name)) => name,
            None => None,
        };
        match disk::write(path, self.buffer.text()) {
            Ok(()) => {
                let path = path.clone();
                self.stamp(&path);
                self.note_saved(&path);
                let path = &path;
                self.buffer.saved();
                if self.armed.as_ref() == Some(path) {
                    self.armed = None;
                }
                // A new file shows in the tree once it is on disk.
                if let Some(tree) = &mut self.tree {
                    tree.refresh();
                }
                self.note = i18n::t("editor.save.done").into();
                if let (Some(root), Some(name)) = (&library, &procedure) {
                    if let Ok(roots) = pado_core::library::skill_roots() {
                        pado_core::library::wrote(root, &roots, name);
                    }
                    if let Some(w) = self.workspace.as_mut() {
                        w.reload_library();
                    }
                    self.note = i18n::t("editor.save.done_versioned").into();
                }
            }
            Err(e) => self.note = i18n::tr!("editor.save.failed_e", e = e).into(),
        }
        cx.notify();
    }
    fn find_text(&mut self, _: &FindText, window: &mut Window, cx: &mut Context<Self>) {
        // The settings cover the editor: Ctrl+F goes to their search box.
        if self.workspace.as_ref().is_some_and(|w| w.open && w.view == workspace::View::Settings) {
            return self.focus_settings_search(window, cx);
        }
        self.open_text_search(false, window, cx);
    }
    fn find_folder(&mut self, _: &FindFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.open_text_search(true, window, cx);
    }
    fn open_text_search(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let source = if folder {
            let Some(root) = self.tree.as_ref().map(|t| t.root().to_path_buf()) else { self.note = i18n::t("editor.folder.open_first").into(); return cx.notify() };
            search::Source::Folder(root)
        } else {
            let Some(path) = self.path.clone() else { self.note = i18n::t("editor.file.open_first").into(); return cx.notify() };
            search::Source::Buffer { path, text: self.text().clone(), epoch: self.document_epoch, revision: self.buffer.revision() }
        };
        let selected = if self.selection().len() <= 2000 { self.selected_text().filter(|s| !s.contains(['\r', '\n']) && s.len() <= 8192) } else { None };
        let query = selected.unwrap_or_else(|| self.last_find.clone());
        if let Some(w) = self.workspace.as_mut() { w.typing = false; }
        self.search_next = None;
        let mut finder = finder::Finder::content(source, &query);
        if let Some(content) = finder.content.as_mut() {
            (content.ignore_case, content.word, content.regex) = (self.find_ignore_case, self.find_word, self.find_regex);
        }
        self.finder = Some(finder);
        window.focus(&self.finder_focus);
        cx.notify();
    }
    /// Ctrl+H: finding in the file, with the row for what each match becomes.
    fn replace_text(&mut self, _: &ReplaceText, window: &mut Window, cx: &mut Context<Self>) {
        self.open_text_search(false, window, cx);
        if let Some(f) = self.finder.as_mut().filter(|f| f.content.is_some()) {
            f.with_replace = true;
        }
    }
    /// Alt+C in the box: whether "Needle" answers a search for "needle".
    fn toggle_case(&mut self, _: &ToggleCase, _: &mut Window, cx: &mut Context<Self>) {
        self.find_ignore_case = !self.find_ignore_case;
        self.find_how_changed(cx);
    }
    /// Alt+W in the box: only where what is typed stands as a word of its own.
    fn toggle_word(&mut self, _: &ToggleWord, _: &mut Window, cx: &mut Context<Self>) {
        self.find_word = !self.find_word;
        self.find_how_changed(cx);
    }
    /// Alt+R in the box: what is typed is a regular expression.
    fn toggle_regex(&mut self, _: &ToggleRegex, _: &mut Window, cx: &mut Context<Self>) {
        self.find_regex = !self.find_regex;
        self.find_how_changed(cx);
    }
    fn find_how_changed(&mut self, cx: &mut Context<Self>) {
        let how = pado_editor::search::How { ignore_case: self.find_ignore_case, word: self.find_word, regex: self.find_regex };
        if let Some(content) = self.finder.as_mut().and_then(|f| f.content.as_mut()) {
            content.set_how(how);
        }
        cx.notify();
    }
    /// Puts the replacement over the match the keys are on, or over every match found, as one
    /// change that one undo takes back. Only in the open file, and only while its text is still
    /// what was searched: a match that is no longer there is not written over.
    fn replace_hits(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(finder) = &self.finder else { return };
        let Some(content) = &finder.content else { return };
        let search::Source::Buffer { path, epoch, revision, .. } = &content.source else { return };
        if content.waiting() {
            self.note = i18n::t("editor.replace.still_searching").into();
            return cx.notify();
        }
        if self.path.as_ref() != Some(path) || self.document_epoch != *epoch || self.buffer.revision() != *revision {
            self.note = i18n::t("editor.replace.file_changed").into();
            return cx.notify();
        }
        let path = path.clone();
        let (query, with, how, limited) = (finder.prompt.text.clone(), finder.replace.text.clone(), content.how(), content.results.limited);
        let hits: Vec<Range<usize>> = if all { content.results.hits.iter().map(|h| h.found.range.clone()).collect() } else { content.results.hits.get(finder.at).map(|h| h.found.range.clone()).into_iter().collect() };
        if hits.is_empty() || with.contains(['\r', '\n']) {
            self.note = i18n::t("editor.replace.nothing").into();
            return cx.notify();
        }
        if hits.iter().any(|r| r.end > self.text().len_chars() || !pado_editor::search::same_how(&self.text().slice(r.clone()).to_string(), &query, how)) {
            self.note = i18n::t("editor.replace.changed_since").into();
            return cx.notify();
        }
        let (count, first) = (hits.len(), hits[0].start);
        // With a regular expression, what its groups took at each place can go into the replacement.
        let edits: Vec<(Range<usize>, String)> = hits.into_iter().map(|r| {
            let put = pado_editor::search::replacement(&self.text().slice(r.clone()).to_string(), &query, &with, how);
            (r, put)
        }).collect();
        let first_len = edits[0].1.chars().count();
        self.invalidate_ai();
        self.more.clear();
        let done = self.buffer.edit_many(&edits);
        self.settle(done, 0, cx);
        // One cursor, where the first change was: not one at every place that changed.
        self.more.clear();
        self.head = (first + first_len).min(self.text().len_chars());
        self.anchor = self.head;
        self.last_find = query;
        self.note = i18n::tr!("editor.replace.done", count = count, v = if all && limited { i18n::t("editor.replace.limited") } else { "" }).into();
        // What is left is looked for again, in the text as it is now.
        let source = search::Source::Buffer { path, text: self.text().clone(), epoch: self.document_epoch, revision: self.buffer.revision() };
        if let Some(f) = self.finder.as_mut() {
            f.rescan(source);
        }
        cx.notify();
    }
    /// What a folder-wide replacement would do, as one string: the second press counts only while
    /// this is still what the first press saw.
    pub(crate) fn folder_replace_stamp(&self) -> Option<String> {
        let finder = self.finder.as_ref()?;
        let content = finder.content.as_ref().filter(|c| c.folder() && !c.waiting())?;
        Some(format!("{}\u{0}{}\u{0}{:?}\u{0}{}", finder.prompt.text, finder.replace.text, content.how(), content.results.hits.len()))
    }
    pub(crate) fn folder_replace_armed(&self) -> bool {
        self.folder_armed.is_some() && self.folder_armed == self.folder_replace_stamp()
    }
    /// Replaces every match found in the folder's files on disk. The first press only says what
    /// it will do; the second, with nothing changed in between, does it. What the files held is
    /// kept so it can be taken back ([`Self::undo_folder_replace`]).
    pub(crate) fn replace_in_folder(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.folder_replace_stamp() else {
            self.note = i18n::t("editor.replace.still_searching").into();
            return cx.notify();
        };
        let Some((root, hits, query, with, how, limited)) = self.finder.as_ref().and_then(|f| {
            let content = f.content.as_ref()?;
            let search::Source::Folder(root) = &content.source else { return None };
            Some((root.clone(), content.results.hits.clone(), f.prompt.text.clone(), f.replace.text.clone(), content.how(), content.results.limited))
        }) else { return };
        if hits.is_empty() {
            self.note = i18n::t("editor.replace.nothing").into();
            return cx.notify();
        }
        if self.tree.as_ref().is_none_or(|tree| tree.root() != root.as_path()) {
            self.note = i18n::t("editor.replace.folder_changed").into();
            return cx.notify();
        }
        if !self.folder_replace_armed() {
            self.folder_armed = Some(stamp);
            return cx.notify();
        }
        self.folder_armed = None;
        let open = self.tabs.paths().to_vec();
        match search::replace_in_folder(&root, &hits, &query, &with, how, &open) {
            Ok(out) => {
                let places: usize = out.done.iter().map(|f| f.places).sum();
                let left = if out.skipped.is_empty() { String::new() } else { i18n::tr!("editor.replace.left", n = out.skipped.len(), v = out.skipped[0].1) };
                self.note = i18n::tr!("editor.replace.folder_done", n = out.done.len(), places = places, v = if limited { i18n::t("editor.replace.limited_short") } else { "" }, left = left).into();
                if !out.done.is_empty() {
                    self.folder_undo = Some(out.done);
                }
                self.last_find = query;
                if let Some(f) = self.finder.as_mut() {
                    f.rescan(search::Source::Folder(root));
                }
            }
            Err(error) => self.note = error.into(),
        }
        cx.notify();
    }
    /// Takes the last folder-wide replacement back, in the files that still hold what it wrote.
    pub(crate) fn undo_folder_replace(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.folder_undo.take() else { return };
        let (back, left) = search::undo_folder(&done);
        self.note = i18n::tr!("editor.replace.undone", back = back, v = if left > 0 { i18n::tr!("editor.replace.undone_left", left = left) } else { String::new() }).into();
        if let Some((root, f)) = self.tree.as_ref().map(|t| t.root().to_path_buf()).zip(self.finder.as_mut()) {
            if f.content.as_ref().is_some_and(|c| c.folder()) {
                f.rescan(search::Source::Folder(root));
            }
        }
        cx.notify();
    }
    fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.next_text(false, window, cx);
    }
    fn find_previous(&mut self, _: &FindPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.next_text(true, window, cx);
    }
    fn next_text(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.last_find.is_empty() { return self.find_text(&FindText, window, cx); }
        self.open_text_search(false, window, cx);
        if let Some(f) = self.finder.as_mut() {
            f.prompt.replace(Some(0..f.prompt.text.encode_utf16().count()), &self.last_find, None, false);
            self.search_next = Some(back);
        }
        // The result returns to the editor without leaving focus on a vanished search box.
        window.focus(&self.focus);
    }
    fn apply_search_hit(&mut self, cx: &mut Context<Self>) {
        let Some(finder) = &self.finder else { return };
        let Some(content) = &finder.content else { return };
        let query = finder.prompt.text.clone();
        let how = content.how();
        self.last_find = query.clone();
        let Some(hit) = content.results.hits.get(finder.at).cloned() else {
            self.note = if content.results.error.is_empty() { i18n::t("editor.search.no_content").into() } else { content.results.error.clone().into() };
            return cx.notify();
        };
        if let search::Source::Folder(root) = &content.source {
            if self.tree.as_ref().is_none_or(|tree| tree.root() != root) {
                self.note = i18n::t("editor.replace.folder_changed").into(); return cx.notify();
            }
        }
        if let search::Source::Buffer { path, epoch, revision, .. } = &content.source {
            if self.path.as_ref() != Some(path) || self.document_epoch != *epoch || self.buffer.revision() != *revision {
                self.note = i18n::t("editor.replace.file_changed").into(); return cx.notify();
            }
        }
        if self.path.as_ref() != Some(&hit.path) { self.load(hit.path.clone(), cx); }
        if self.path.as_ref() != Some(&hit.path) || hit.found.range.end > self.text().len_chars() || !pado_editor::search::same_how(&self.text().slice(hit.found.range.clone()).to_string(), &query, how) {
            self.note = i18n::t("editor.search.changed").into(); return cx.notify();
        }
        self.invalidate_ai();
        self.more.clear();
        self.anchor = hit.found.range.start;
        self.head = hit.found.range.end;
        self.marked = None;
        self.goal_col = None;
        self.scroll = (self.folds.row_of(hit.found.line) as f32 - (self.rows as f32 / 3.).floor()).max(0.);
        self.note = i18n::tr!("editor.search.at", file_name = file_name(&hit.path), v = hit.found.line+1).into();
        cx.notify();
    }
    /// Ctrl+P: the box that opens a file by a few letters of its name.
    fn quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree.as_ref().map(|t| t.root().to_path_buf()) else {
            self.note = i18n::t("editor.search.open_folder").into();
            return cx.notify();
        };
        if let Some(w) = self.workspace.as_mut() { w.typing = false; }
        self.search_next = None;
        let kept = self.files_kept.as_ref().filter(|(r, _)| *r == root).map(|(_, files)| files.clone());
        self.finder = Some(finder::Finder::open(&root, kept));
        window.focus(&self.finder_focus);
        cx.notify();
    }
    /// Ctrl+Shift+[: the block each cursor is in folds; again, the one around it.
    fn fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        let mut lines: Vec<usize> = self.sels().iter().map(|s| self.text().char_to_line(s.head)).collect();
        lines.dedup();
        let mut any = false;
        for line in lines {
            // A cursor in what another cursor just folded asks nothing more.
            if !self.folds.is_hidden(line) {
                any |= self.folds.fold(self.buffer.text(), line);
            }
        }
        if !any {
            self.note = i18n::t("editor.fold.none").into();
            return cx.notify();
        }
        self.folded(cx);
    }
    /// Ctrl+Shift+]: what each cursor's line is folded in, or folds, opens.
    fn unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        for s in self.sels() {
            let line = self.text().char_to_line(s.head);
            self.folds.unfold(line);
        }
        cx.notify();
    }
    fn fold_all(&mut self, _: &FoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.folds.fold_all(self.buffer.text());
        self.folded(cx);
    }
    fn unfold_all(&mut self, _: &UnfoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.folds.unfold_all();
        cx.notify();
    }
    /// After a fold: a cursor it hid goes to the end of the line that stays.
    fn folded(&mut self, cx: &mut Context<Self>) {
        let lines = self.text().len_lines();
        let sels: Vec<Sel> = self.sels().into_iter().map(|s| {
            let line = self.text().char_to_line(s.head);
            if self.folds.is_hidden(line) { Sel::caret(self.offset(self.folds.line_of(self.folds.row_of(line), lines), usize::MAX)) } else { s }
        }).collect();
        let main = sels.last().map_or(self.head, |s| s.head);
        self.set_sels(cursors::normalize(sels), main);
        self.scroll = self.scroll.min(self.rows_total().saturating_sub(1) as f32);
        self.reveal();
        cx.notify();
    }
    /// A click on a fold's triangle folds or unfolds it. True when the click was one.
    fn fold_click(&mut self, at: Point<Pixels>) -> bool {
        let Some(bounds) = self.bounds else { return false };
        let x = at.x - bounds.left();
        if x < px(fold_mark_x() - 2.) || x >= px(gutter()) {
            return false;
        }
        let row = ((at.y - bounds.top()) / self.line_height).floor().max(0.) as usize;
        let line = self.folds.line_of(self.scroll.floor() as usize + row, self.text().len_lines());
        if !self.folds.folded(line) && !pado_editor::fold::foldable(self.text(), line) {
            return false;
        }
        self.folds.toggle(self.buffer.text(), line);
        let lines = self.text().len_lines();
        let sels: Vec<Sel> = self.sels().into_iter().map(|s| {
            let l = self.text().char_to_line(s.head);
            if self.folds.is_hidden(l) { Sel::caret(self.offset(self.folds.line_of(self.folds.row_of(l), lines), usize::MAX)) } else { s }
        }).collect();
        let main = sels.last().map_or(self.head, |s| s.head);
        self.set_sels(cursors::normalize(sels), main);
        true
    }
    /// Where this side is in its file, to keep while the other side takes the keys.
    fn pane(&self) -> Option<split::Pane> {
        Some(split::Pane { path: self.path.clone()?, sels: self.sels(), scroll: self.scroll, folds: self.folds.clone() })
    }
    /// The text the other side of a split shows, with its colours: this side's when it is the
    /// same file, else the copy kept for its tab.
    fn other_doc(&self) -> Option<(&Rope, Option<&Syntax>)> {
        let other = self.split.other.as_ref()?;
        if self.path.as_ref() == Some(&other.path) {
            return Some((self.buffer.text(), self.syntax.as_ref()));
        }
        self.parked.get(&other.path).map(|d| (d.buffer.text(), d.syntax.as_ref()))
    }
    /// Ctrl+\: splits the editor, or joins it back into the side being typed in.
    fn split_editor(&mut self, _: &SplitEditor, _: &mut Window, cx: &mut Context<Self>) {
        let current = self.pane();
        self.split.toggle(current);
        self.other_bounds = None;
        cx.notify();
    }
    /// Ctrl+1 and Ctrl+2: the keys go to the left or the right side.
    fn focus_left_pane(&mut self, _: &FocusLeftPane, _: &mut Window, cx: &mut Context<Self>) {
        if self.split.is_other(false) { self.change_sides(cx); }
    }
    fn focus_right_pane(&mut self, _: &FocusRightPane, _: &mut Window, cx: &mut Context<Self>) {
        if self.split.is_other(true) { self.change_sides(cx); }
    }
    /// The other side of the split takes the keys, as it was left; this side is kept as it is.
    fn change_sides(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.pane() else { return };
        let Some(next) = self.split.swap(current) else { return };
        if self.path.as_ref() != Some(&next.path) {
            self.load(next.path.clone(), cx);
            // The file couldn't be shown (it says why): the split goes rather than show it twice.
            if self.path.as_ref() != Some(&next.path) {
                self.split.other = None;
                return cx.notify();
            }
        }
        let rows = next.folds.rows(self.text().len_lines());
        let next = next.clamped(self.text().len_chars(), rows);
        self.folds = next.folds;
        self.scroll = next.scroll;
        let main = next.sels.last().map_or(0, |s| s.head);
        self.set_sels(next.sels, main);
        (self.goal_col, self.marked) = (None, None);
        cx.notify();
    }
    /// The two sides of a split editor, each under its file's name; the one typed in is marked.
    fn render_split(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = ui::pal();
        let other = self.split.other.as_ref().map(|o| file_name(&o.path)).unwrap_or_default();
        let mine = self.path.as_deref().map(file_name).unwrap_or_default();
        let head = |id: &'static str, name: String, typed: bool| div().id(id).h(px(24.)).flex_none().px(px(12.)).flex().items_center().font(font(ui::UI)).text_size(px(11.5))
            .text_color(ui::c(if typed { p.fg } else { p.fg3 })).border_b_1().border_color(ui::c(if typed { theme::SEAL } else { p.line })).whitespace_nowrap().overflow_hidden().child(name);
        let typed = div().flex_1().min_w(px(0.)).overflow_hidden().flex().flex_col()
            .child(head("split-typed", mine, true).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
            .child(Lines { editor: cx.entity() });
        let shown = div().flex_1().min_w(px(0.)).overflow_hidden().flex().flex_col().cursor(CursorStyle::Arrow)
            .child(head("split-other", other, false).cursor(CursorStyle::PointingHand).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.change_sides(cx); })))
            .child(OtherLines { editor: cx.entity() });
        let (left, right) = if self.split.other_right { (typed, shown) } else { (shown, typed) };
        div().flex_1().min_h(px(0.)).flex().flex_row().child(left).child(right.border_l_1().border_color(ui::c(p.line)))
    }
    /// Ctrl+Shift+P: every command by its name, with the keys that do it in the code.
    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.workspace.as_mut() { w.typing = false; }
        self.search_next = None;
        let keys = commands::ALL.iter().map(|c| window.highest_precedence_binding_for_action_in((c.action)().as_ref(), &self.focus).map_or(String::new(), |b| commands::shown_keys(b.keystrokes()))).collect();
        self.finder = Some(finder::Finder::commands(commands::labels(), keys));
        window.focus(&self.finder_focus);
        cx.notify();
    }
    fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_next = None;
        // A walk that has just finished is kept even when the box closes before the next tick.
        if let Some(kept) = self.finder.as_mut().and_then(|f| { f.poll(); f.to_keep() }) { self.files_kept = Some(kept); }
        self.finder = None;
        self.finder_bounds = None;
        window.focus(&self.focus);
        cx.notify();
    }
    /// Opens the file the box's keys are on.
    fn finder_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.as_ref().is_some_and(|f| f.prompt.marked.is_some() || f.replace.marked.is_some()) { return; }
        // A command is sent once the box is gone, to the code, as its keys there would.
        if let Some(chosen) = self.finder.as_ref().filter(|f| f.commands.is_some()).map(|f| f.chosen_index()) {
            self.close_finder(window, cx);
            if let Some(i) = chosen { window.dispatch_action((commands::ALL[i].action)(), cx); }
            return;
        }
        // Enter in the replacement's row replaces the match the keys are on and stays.
        if self.finder.as_ref().is_some_and(|f| f.replacing && f.content.is_some()) {
            return self.replace_hits(false, cx);
        }
        if self.finder.as_ref().is_some_and(|f| f.content.as_ref().is_some_and(|s| s.waiting())) { return; }
        if self.finder.as_ref().is_some_and(|f| f.content.is_some()) {
            self.apply_search_hit(cx);
            return self.close_finder(window, cx);
        }
        let picked = self.finder.as_ref().and_then(|f| f.chosen().map(String::from));
        let root = self.tree.as_ref().map(|t| t.root().to_path_buf());
        self.close_finder(window, cx);
        if let (Some(file), Some(root)) = (picked, root) {
            // A kept list can still name a file deleted since; the walk behind it drops it.
            if !root.join(&file).is_file() {
                if let Some((_, files)) = self.files_kept.as_mut() { files.retain(|f| *f != file); }
                self.note = i18n::tr!("editor.note.gone", file_name = file).into();
                return cx.notify();
            }
            self.load(root.join(file), cx);
        }
    }
    fn attach_current_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        let relative = self.tree.as_ref().and_then(|t| path.strip_prefix(t.root()).ok()).unwrap_or(&path);
        let context = i18n::tr!("editor.context.file", v = relative.display());
        self.focus_agent(&FocusAgent, window, cx);
        if let Some(w) = self.workspace.as_mut() {
            if let Some(prompt) = w.input.as_mut() { prompt.replace(None, &context, None, false); }
        }
        cx.notify();
    }
    /// Ctrl+L: to the box where the agent is asked, opening the panel if it is away.
    fn focus_agent(&mut self, _: &FocusAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        if let Some(w) = self.workspace.as_mut() {
            w.open = true;
            w.view = workspace::View::Tasks;
            w.typing = true;
            w.input.get_or_insert_with(ai::Prompt::chat);
            window.focus(&self.native_input_focus);
        }
        cx.notify();
    }
    /// Ctrl+/: toggle the agent/model/effort sheet right above the composer.
    fn toggle_model_picker(&mut self, _: &ToggleModelPicker, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        if let Some(w) = self.workspace.as_mut() {
            if !w.open || w.view != workspace::View::Tasks {
                w.open = true;
                w.view = workspace::View::Tasks;
                w.set_picking(true);
            } else {
                let on = !w.picking;
                w.set_picking(on);
            }
            window.focus(&self.native_input_focus);
        }
        cx.notify();
    }
    /// Ctrl+Shift+L: the work board, as its rail button opens it.
    fn toggle_board(&mut self, _: &ToggleBoard, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.toggle_view(workspace::View::Board, window, cx);
    }
    /// The review of what changed, as its rail button opens it (from the palette).
    fn toggle_review(&mut self, _: &ToggleReview, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.toggle_view(workspace::View::Review, window, cx);
    }
    /// The five-minute sample (from the palette).
    fn start_sample_action(&mut self, _: &StartSample, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.start_sample(window, cx);
    }
    /// Ctrl+,: toggle the native settings panel.
    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        if let Some(w) = self.workspace.as_mut() {
            w.open = !(w.open && w.view == workspace::View::Settings);
            w.view = workspace::View::Settings;
            w.picking = false;
            w.typing = false;
        }
        cx.notify();
    }
    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.load(path, cx)).ok();
            }
        })
        .detach();
    }

    /// The folder the tree shows, where files are made, renamed and deleted.
    fn tree_root(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let root = self.tree.as_ref().map(|t| t.root().to_path_buf());
        if root.is_none() {
            self.note = i18n::t("editor.folder.open_first").into();
            cx.notify();
        }
        root
    }
    /// Makes a new, empty file where the system's dialog says, in the folder of the file being
    /// shown (or the tree's top), and opens it.
    /// A button of the explorer's header, from the header or its "⋯" menu.
    fn tree_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_more = false;
        match id {
            "tree-new-file" => self.new_file(&NewFile, window, cx),
            "tree-rename-file" => self.rename_file(&RenameFile, window, cx),
            "tree-delete-file" => self.delete_file(&DeleteFile, window, cx),
            _ => {
                self.structure_view = !self.structure_view;
                cx.notify();
            }
        }
    }
    fn new_file(&mut self, _: &NewFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree_root(cx) else { return };
        let dir = self.path.as_ref().and_then(|p| p.parent()).filter(|d| d.starts_with(&root)).map(PathBuf::from).unwrap_or_else(|| root.clone());
        let picked = cx.prompt_for_new_path(&dir, None);
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                this.update(cx, |this, cx| match pado_editor::files::create(&root, &path) {
                    Ok(()) => {
                        if let Some(tree) = &mut this.tree {
                            tree.refresh();
                        }
                        this.load(path, cx);
                    }
                    Err(error) => {
                        this.note = error.into();
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }
    /// Gives the file being shown the name picked in the system's dialog. Saved first, so what
    /// moves is what is shown.
    fn rename_file(&mut self, _: &RenameFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree_root(cx) else { return };
        let Some(path) = self.path.clone() else {
            self.note = i18n::t("editor.rename.open_first").into();
            return cx.notify();
        };
        if self.buffer.dirty() {
            self.note = i18n::t("editor.rename.save_first").into();
            return cx.notify();
        }
        let dir = path.parent().map(PathBuf::from).unwrap_or_else(|| root.clone());
        let name = file_name(&path);
        let picked = cx.prompt_for_new_path(&dir, Some(name.as_str()));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(to))) = picked.await {
                this.update(cx, |this, cx| match pado_editor::files::rename(&root, &path, &to) {
                    // Closed under the old name and opened under the new one: the text is the same.
                    Ok(()) => {
                        if let Some(index) = this.tabs.position(&path) {
                            this.finish_close(index, cx);
                        }
                        if let Some(tree) = &mut this.tree {
                            tree.refresh();
                        }
                        this.load(to, cx);
                    }
                    Err(error) => {
                        this.note = error.into();
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }
    /// Deletes the file being shown, after the system's own dialog says yes.
    fn delete_file(&mut self, _: &DeleteFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree_root(cx) else { return };
        let Some(path) = self.path.clone() else {
            self.note = i18n::t("editor.delete.open_first").into();
            return cx.notify();
        };
        let unsaved = if self.buffer.dirty() { i18n::t("editor.delete.unsaved") } else { "" };
        let detail = i18n::tr!("editor.delete.detail", v = path.display(), unsaved = unsaved);
        let answer = ui::ask(window, PromptLevel::Warning, &i18n::tr!("editor.delete.title", file_name = file_name(&path)), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| match pado_editor::files::delete(&root, &path) {
                    Ok(()) => {
                        if let Some(index) = this.tabs.position(&path) {
                            this.finish_close(index, cx);
                        }
                        this.on_disk.remove(&path);
                        if let Some(tree) = &mut this.tree {
                            tree.refresh();
                        }
                        this.note = i18n::tr!("editor.delete.done", file_name = file_name(&path)).into();
                        cx.notify();
                    }
                    Err(error) => {
                        this.note = error.into();
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// Puts the line that far down the scroll bar at the top.
    fn scroll_to_y(&mut self, y: Pixels) {
        let Some(bounds) = self.bounds else { return };
        let last = self.rows_total().saturating_sub(1) as f32;
        let share = ((y - bounds.top()) / bounds.size.height).clamp(0., 1.);
        self.scroll = (share * (last + self.rows as f32) - self.rows as f32 / 2.).clamp(0., last).floor();
    }
    fn mouse_down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(w)=self.workspace.as_mut(){w.typing=false;}
        self.ai_prompt = None;
        // A click on the other side of a split gives it the keys.
        if self.split.is_split() && self.other_bounds.is_some_and(|b| b.contains(&e.position)) {
            return self.change_sides(cx);
        }
        if self.path.is_some() && self.bounds.is_some_and(|b| e.position.x >= b.right() - px(SCROLL_BAR) && self.rows_total() > self.rows) {
            self.scrolling = true;
            self.scroll_to_y(e.position.y);
            return cx.notify();
        }
        if self.fold_click(e.position) {
            return cx.notify();
        }
        self.selecting = true;
        self.goal_col = None;
        // Alt and a click leaves the cursors there are and adds one.
        if e.modifiers.alt {
            let at = self.offset_at(e.position);
            let mut all = self.sels();
            all.push(Sel::caret(at));
            self.set_sels(all, at);
            self.selecting = false;
            self.note = i18n::tr!("editor.cursors", v = self.more.len() + 1).into();
            return cx.notify();
        }
        self.move_to(self.offset_at(e.position), e.modifiers.shift, cx);
    }
    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
        self.scrolling = false;
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.scrolling {
            self.scroll_to_y(e.position.y);
            return cx.notify();
        }
        if self.selecting {
            self.move_to(self.offset_at(e.position), true, cx);
        }
    }
    fn wheel(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = e.delta.pixel_delta(self.line_height).y / self.line_height;
        // Over the other side of a split, that side scrolls.
        if let (Some(b), Some(total)) = (self.other_bounds, self.other_doc().map(|(text, _)| text.len_lines())) && self.split.is_split() && b.contains(&e.position) {
            if let Some(other) = self.split.other.as_mut() {
                other.scroll = (other.scroll - lines).clamp(0., other.folds.rows(total).saturating_sub(1) as f32);
            }
            return cx.notify();
        }
        let last = self.rows_total().saturating_sub(1) as f32;
        self.scroll = (self.scroll - lines).clamp(0., last);
        cx.notify();
    }

    fn tab_wheel(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(36.));
        // Keep trackpad horizontal gestures; map an ordinary wheel to the same axis.
        let by = if delta.x.abs() > delta.y.abs() { delta.x } else { delta.y };
        let offset = self.tab_scroll.offset().x + by;
        self.tab_scroll.set_offset(point(offset.clamp(-self.tab_scroll.max_offset().width, px(0.)), px(0.)));
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

impl Editor {
    /// Typed and composed text goes to the terminal: its panel has the keyboard.
    fn in_terminal(&self, window: &Window) -> bool {
        self.terminal_open && !self.terminals.is_empty() && self.terminal_focus.is_focused(window)
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, window: &mut Window, _: &mut Context<Self>) -> Option<String> {
        if self.in_terminal(window) {
            let units = self.terminal_marked.encode_utf16().count();
            *actual = Some(0..units);
            return Some(self.terminal_marked.clone());
        }
        if let Some(p) = self.workspace_input() { *actual = Some(range.clone()); return Some(p.read(range)); }
        let r = self.from_utf16(&range);
        actual.replace(self.to_utf16(&r));
        Some(self.text().slice(r).to_string())
    }

    fn selected_text_range(&mut self, _: bool, window: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        if self.in_terminal(window) {
            let units = self.terminal_marked.encode_utf16().count();
            return Some(UTF16Selection { range: units..units, reversed: false });
        }
        if let Some(p) = self.workspace_input() { return Some(UTF16Selection { range: p.selection.clone(), reversed: false }); }
        Some(UTF16Selection { range: self.to_utf16(&self.selection()), reversed: self.head < self.anchor })
    }

    fn marked_text_range(&self, window: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if self.in_terminal(window) {
            return Some(0..self.terminal_marked.encode_utf16().count()).filter(|r| !r.is_empty());
        }
        if let Some(p) = self.workspace_input() { return p.marked.clone(); }
        self.marked.as_ref().map(|r| self.to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, _: &mut Context<Self>) {
        if self.in_terminal(window) {
            return self.terminal_marked.clear();
        }
        if let Some(p) = self.workspace_input_mut() { p.marked = None; return; }
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Text that is finished (typed, or composed and committed) is sent to the shell as it is.
        if self.in_terminal(window) {
            self.terminal_marked.clear();
            if let Some(terminal) = self.terminals.get_mut(self.terminal_tab).filter(|_| !new.is_empty()) {
                terminal.send(new);
            }
            return cx.notify();
        }
        if let Some(p) = self.workspace_input_mut() { p.replace(range, new, None, false); return cx.notify(); }
        // Plain typing goes to every cursor; what an input method is still composing goes to one.
        if range.is_none() && self.marked.is_none() {
            return self.insert(new, cx);
        }
        let r = range.map(|r| self.from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selection());
        self.edit(r, new, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        // Text still being composed is shown at the cursor and not sent yet.
        if self.in_terminal(window) {
            self.terminal_marked = new.chars().take(200).collect();
            return cx.notify();
        }
        if let Some(p) = self.workspace_input_mut() { p.replace(range, new, selected, true); return cx.notify(); }
        let r = range.map(|r| self.from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selection());
        let start = r.start;
        self.edit(r, new, cx);
        let chars = new.chars().count();
        self.marked = (chars > 0).then(|| start..start + chars);
        if let Some(sel) = selected {
            // Given in UTF-16 units inside the new text.
            let at = |units: usize| {
                let mut seen = 0;
                new.chars().take_while(|c| { let before = seen; seen += c.len_utf16(); before < units }).count()
            };
            self.anchor = start + at(sel.start);
            self.head = start + at(sel.end);
        }
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        if self.in_terminal(window) {
            return self.terminal_caret;
        }
        if self.finder.is_some() { return self.finder_bounds; }
        if self.workspace.as_ref().is_some_and(|w| w.typing) { return self.native_input_bounds; }
        let bounds = self.bounds?;
        let (line, col) = self.position(self.from_utf16(&range).start);
        let (_, shaped) = self.shown.iter().find(|(l, _)| *l == line)?;
        let byte = drawn_line(self.text(), line).char_indices().nth(col).map_or(shaped.len(), |(i, _)| i);
        let origin = point(bounds.left() + px(gutter()) + shaped.x_for_index(byte), bounds.top() + self.line_height * (self.folds.row_of(line) as f32 - self.scroll.floor()));
        Some(Bounds::new(origin, size(px(2.), self.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text().char_to_utf16_cu(self.offset_at(p)))
    }
}

/// Draws the lines that fit, each shaped on its own; nothing off screen is touched.
/// No line is drawn past its first this many chars. The editor doesn't scroll sideways, so no
/// screen shows more of a line, and shaping all of a 5 MB line took seconds on every key.
const DRAWN_CHARS: usize = 4096;

/// The line as drawn: no line break, a tab as one space so byte positions stay the same, and
/// no further than [`DRAWN_CHARS`].
fn drawn_line(text: &Rope, line: usize) -> String {
    text.line(line).chars().take(cursors::line_len(text, line).min(DRAWN_CHARS)).map(|c| if c == '\t' { ' ' } else { c }).collect()
}

/// The lines on screen as runs with nothing folded inside, for the colours.
fn stretches(on_screen: &[usize]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    for &l in on_screen {
        match out.last_mut() {
            Some(r) if r.end == l => r.end += 1,
            _ => out.push(l..l + 1),
        }
    }
    out
}

/// A line in coloured stretches with plain text between them; a span never ends inside a char.
fn code_runs(text: &str, spans: Vec<pado_editor::Span>, font: &gpui::Font) -> Vec<TextRun> {
    let run = |len: usize, color: u32| TextRun { len, font: font.clone(), color: rgb(color).into(), background_color: None, underline: None, strikethrough: None };
    let mut runs = vec![];
    let mut at = 0;
    for span in spans {
        let (start, end) = (span.start.min(text.len()), span.end.min(text.len()));
        if start < at || start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if start > at {
            runs.push(run(start - at, PLAIN));
        }
        runs.push(run(end - start, colour(span.kind)));
        at = end;
    }
    if at < text.len() || runs.is_empty() {
        runs.push(run(text.len() - at, PLAIN));
    }
    runs
}

/// The other side of a split editor: its file's lines, numbers, folds and cursors, not typed in.
struct OtherLines {
    editor: Entity<Editor>,
}

impl IntoElement for OtherLines {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for OtherLines {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.flex_grow = 1.;
        style.flex_basis = px(0.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let height = window.line_height();
        let rows = ((bounds.size.height / height).floor() as usize).max(1);
        let ed = self.editor.read(cx);
        let (Some(other), Some((text, syntax))) = (ed.split.other.as_ref(), ed.other_doc()) else { return };
        let total = text.len_lines();
        let first = other.scroll.floor() as usize;
        let on_screen: Vec<usize> = (first..(first + rows).min(other.folds.rows(total))).map(|row| other.folds.line_of(row, total)).collect();
        let mut colours = syntax.map(|s| stretches(&on_screen).iter().flat_map(|r| s.spans_within(text, r.clone(), DRAWN_CHARS * 4)).collect::<Vec<_>>()).unwrap_or_default().into_iter();
        let heads: Vec<usize> = other.sels.iter().map(|s| s.head.min(text.len_chars())).collect();
        // (line, text, folded, the columns of the cursors on it)
        let lines: Vec<(usize, String, bool, Vec<usize>)> = on_screen
            .iter()
            .map(|&l| {
                let start = text.line_to_char(l);
                (l, drawn_line(text, l), other.folds.folded(l), heads.iter().filter(|h| text.char_to_line(**h) == l).map(|h| h - start).collect())
            })
            .collect();
        let palette = ui::pal();
        let show_numbers = theme::editor_prefs().line_numbers;
        let plain = |len: usize, color: u32| TextRun { len, font: style.font(), color: gpui::rgb(color).into(), background_color: None, underline: None, strikethrough: None };
        for (row, (line, text, folded, cols)) in lines.into_iter().enumerate() {
            let y = bounds.top() + height * row as f32;
            let x = bounds.left() + px(gutter());
            if show_numbers {
                let number: SharedString = format!("{:>5}", line + 1).into();
                let shaped = window.text_system().shape_line(number.clone(), font_size, &[plain(number.len(), palette.fg4)], None);
                let _ = shaped.paint(point(bounds.left() + px(8.), y), height, window, cx);
            }
            let runs = code_runs(&text, colours.next().unwrap_or_default(), &style.font());
            let shaped = window.text_system().shape_line(text.clone().into(), font_size, &runs, None);
            let _ = shaped.paint(point(x, y), height, window, cx);
            if folded {
                let mark = window.text_system().shape_line("▸".into(), font_size, &[plain("▸".len(), palette.fg2)], None);
                let _ = mark.paint(point(bounds.left() + px(fold_mark_x()), y), height, window, cx);
                let rest = window.text_system().shape_line(" ⋯ ".into(), font_size, &[plain(" ⋯ ".len(), palette.fg3)], None);
                let _ = rest.paint(point(x + shaped.width + px(6.), y), height, window, cx);
            }
            // Where the cursors were left, faint: this side isn't typed in.
            for col in cols {
                let byte = text.char_indices().nth(col).map_or(text.len(), |(i, _)| i);
                window.paint_quad(fill(Bounds::new(point(x + shaped.x_for_index(byte), y), size(px(2.), height)), gpui::rgb(palette.fg4)));
            }
        }
        self.editor.update(cx, |ed, _| ed.other_bounds = Some(bounds));
    }
}

struct Lines {
    editor: Entity<Editor>,
}

impl IntoElement for Lines {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Lines {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.flex_grow = 1.;
        style.flex_basis = px(0.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let height = window.line_height();
        let rows = ((bounds.size.height / height).floor() as usize).max(1);

        let ed = self.editor.read(cx);
        let focus = ed.focus.clone();
        let first = ed.scroll.floor() as usize;
        let total_lines = ed.text().len_lines();
        // The lines the rows on screen show: a folded line stands for the lines under it.
        let on_screen: Vec<usize> = (first..(first + rows).min(ed.rows_total())).map(|row| ed.folds.line_of(row, total_lines)).collect();
        let all = ed.sels();
        let marked = ed.marked.clone();
        // (line, text as drawn, its length in chars, where it starts in chars, its fold: Some(true) folded, Some(false) can be)
        let lines: Vec<(usize, String, usize, usize, Option<bool>)> = on_screen.iter().map(|&l| (l, drawn_line(ed.text(), l), ed.line_len(l), ed.text().line_to_char(l), if ed.folds.folded(l) { Some(true) } else { pado_editor::fold::foldable(ed.text(), l).then_some(false) })).collect();
        let stretches = stretches(&on_screen);
        // Colours for the lines on screen only.
        // Errors are drawn last, so a warning on the same code doesn't hide one.
        let mut problems = ed.problems.clone();
        problems.sort_by_key(|d| std::cmp::Reverse(d.severity));
        let mut colours = ed.syntax.as_ref().map(|s| stretches.iter().flat_map(|r| s.spans_within(ed.text(), r.clone(), DRAWN_CHARS * 4)).collect::<Vec<_>>()).unwrap_or_default().into_iter();
        // Not under the completion list: the two would sit on each other.
        let ghost = ed.suggestion.as_ref().filter(|s| !s.editing && s.target.is_none() && completion::ghost_shown(ed.completion_shown())).map(|s| (s.stamp.range.start, s.replacement.clone()));
        // A suggestion for a cursor inside a line, drawn once the lines are: on a plate under it.
        let mut floating = None;
        let palette = ui::pal();
        // The line the cursor is on is lit, unless something is selected: then the selection speaks.
        let cursor_line = (all.len() == 1 && all[0].range().is_empty()).then(|| ed.position(ed.head).0);
        let (total, top, dragging) = (ed.rows_total(), ed.scroll, ed.scrolling);
        let marks: Vec<(usize, bool)> = ed.problems.iter().map(|d| (ed.folds.row_of(d.line as usize), d.severity <= 1)).collect();
        let changed = ed.line_changes.marks.clone();

        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let focused = focus.is_focused(window);
        let run = |len: usize, color: u32| TextRun { len, font: style.font(), color: rgb(color).into(), background_color: None, underline: None, strikethrough: None };
        let mut shown = Vec::with_capacity(lines.len());
        let show_numbers = theme::editor_prefs().line_numbers;
        for (row, (line, text, chars, start, fold)) in lines.into_iter().enumerate() {
            let y = bounds.top() + height * row as f32;
            let x = bounds.left() + px(gutter());
            let byte_of = |col: usize| text.char_indices().nth(col).map_or(text.len(), |(i, _)| i);
            let number: SharedString = format!("{:>5}", line + 1).into();
            let lit = cursor_line == Some(line);
            if lit {
                window.paint_quad(fill(Bounds::from_corners(point(bounds.left(), y), point(bounds.right(), y + height)), gpui::rgb(palette.raised)));
            }
            // What changed against the turn or the commit (`line_changes`): a bar at the gutter's
            // left edge, green for new lines and amber for changed ones; a red notch where lines went.
            match changed.get(&line) {
                Some(pado_editor::hunk::LineMark::Added) => window.paint_quad(fill(Bounds::new(point(bounds.left() + px(2.), y), size(px(3.), height)), gpui::rgb(palette.ok))),
                Some(pado_editor::hunk::LineMark::Modified) => window.paint_quad(fill(Bounds::new(point(bounds.left() + px(2.), y), size(px(3.), height)), gpui::rgb(palette.warn))),
                Some(pado_editor::hunk::LineMark::RemovedAbove) => window.paint_quad(fill(Bounds::new(point(bounds.left() + px(1.), y - px(1.5)), size(px(8.), px(3.))), gpui::rgb(palette.err))),
                None => {}
            }
            if line + 1 == total_lines && changed.contains_key(&total_lines) {
                window.paint_quad(fill(Bounds::new(point(bounds.left() + px(1.), y + height - px(1.5)), size(px(8.), px(3.))), gpui::rgb(palette.err)));
            }
            let number_run = TextRun { len: number.len(), font: style.font(), color: gpui::rgb(if lit { palette.fg2 } else { palette.fg4 }).into(), background_color: None, underline: None, strikethrough: None };
            let shaped_number = window.text_system().shape_line(number.clone(), font_size, &[number_run], None);
            let runs = code_runs(&text, colours.next().unwrap_or_default(), &style.font());
            let shaped = window.text_system().shape_line(text.clone().into(), font_size, &runs, None);

            // The part of the selection on this line; a selected line break shows as a little extra.
            for selection in all.iter().map(Sel::range).filter(|r| !r.is_empty()) {
                let (from, to) = (selection.start.max(start), selection.end.min(start + chars + 1));
                if from < to {
                    let x0 = shaped.x_for_index(byte_of(from - start));
                    let x1 = shaped.x_for_index(byte_of((to - start).min(chars))) + if to - start > chars { px(6.) } else { px(0.) };
                    window.paint_quad(fill(Bounds::from_corners(point(x + x0, y), point(x + x1, y + height)), rgba(0x3b82f655)));
                }
            }
            if let Some(m) = marked.as_ref().filter(|m| m.start >= start && m.start <= start + chars) {
                let x0 = shaped.x_for_index(byte_of(m.start - start));
                let x1 = shaped.x_for_index(byte_of((m.end - start).min(chars)));
                window.paint_quad(fill(Bounds::from_corners(point(x + x0, y + height - px(2.)), point(x + x1, y + height - px(1.))), rgb(0xd7dae0)));
            }
            for problem in problems.iter().filter(|d| (d.line as usize..=d.end_line as usize).contains(&line)) {
                let from_col = if problem.line as usize == line { pado_lsp::char_col(&text, problem.col) } else { 0 };
                let to_col = if problem.end_line as usize == line { pado_lsp::char_col(&text, problem.end_col) } else { chars };
                let x0 = shaped.x_for_index(byte_of(from_col));
                // Something with no width (a missing bracket) still gets a mark.
                let x1 = shaped.x_for_index(byte_of(to_col.max(from_col))).max(x0 + px(6.));
                let colour = if problem.severity <= 1 { 0xe06c75 } else { 0xd19a66 };
                window.paint_quad(fill(Bounds::from_corners(point(x + x0, y + height - px(3.)), point(x + x1, y + height - px(1.))), rgb(colour)));
            }
            if show_numbers {
                let _ = shaped_number.paint(point(bounds.left() + px(8.), y), height, window, cx);
            }
            let _ = shaped.paint(point(x, y), height, window, cx);
            // A block that can fold has a triangle at the gutter's right; a folded one points at
            // its line, and the line ends in a mark for what is hidden.
            if let Some(folded) = fold {
                let mark: SharedString = if folded { "▸" } else { "▾" }.into();
                let colour = gpui::rgb(if folded { palette.fg2 } else { palette.fg4 });
                let shaped_mark = window.text_system().shape_line(mark.clone(), font_size, &[TextRun { len: mark.len(), font: style.font(), color: colour.into(), background_color: None, underline: None, strikethrough: None }], None);
                let _ = shaped_mark.paint(point(bounds.left() + px(fold_mark_x()), y), height, window, cx);
                if folded {
                    let rest: SharedString = " ⋯ ".into();
                    let shaped_rest = window.text_system().shape_line(rest.clone(), font_size, &[TextRun { len: rest.len(), font: style.font(), color: gpui::rgb(palette.fg3).into(), background_color: Some(gpui::rgb(palette.raised).into()), underline: None, strikethrough: None }], None);
                    let _ = shaped_rest.paint(point(x + shaped.width + px(6.), y), height, window, cx);
                }
            }
            // The suggestion, faint, where the cursor is. At a line's end it follows the text.
            // Inside a line it goes on a plate just under the cursor instead: over the line it
            // would hide the text that is really there.
            if let Some((at, text)) = ghost.as_ref().filter(|(at, _)| *at >= start && *at <= start + chars && self.editor.read(cx).position(*at).0 == line) {
                let from = shaped.x_for_index(byte_of(*at - start));
                // A suggestion of several lines: its first line where the cursor is, the rest on
                // a plate under it, each with its own indentation.
                let mut rows: Vec<ShapedLine> = vec![];
                for row in text.split('\n').map(|row| row.trim_end_matches('\r')) {
                    rows.push(window.text_system().shape_line(row.to_string().into(), font_size, &[run(row.len(), 0x788496)], None));
                }
                if *at == start + chars {
                    let rest = rows.split_off(1.min(rows.len()));
                    if let Some(first) = rows.first() {
                        let _ = first.paint(point(x + from, y), height, window, cx);
                    }
                    if !rest.is_empty() {
                        floating = Some((point(x, y + height), rest));
                    }
                } else {
                    floating = Some((point(x + from, y + height), rows));
                }
            }
            // A cursor sits at a line's end only when it really is on this line.
            for head in all.iter().map(|s| s.head).filter(|h| focused && *h >= start && *h <= start + chars) {
                if self.editor.read(cx).position(head).0 == line {
                    let at = shaped.x_for_index(byte_of(head - start));
                    window.paint_quad(fill(Bounds::new(point(x + at, y), size(px(2.), height)), gpui::rgb(theme::SEAL)));
                }
            }
            shown.push((line, shaped));
        }

        if let Some((at, rows)) = floating {
            let width = rows.iter().fold(px(0.), |widest, row| if row.width > widest { row.width } else { widest });
            let plate = Bounds::new(point(at.x - px(5.), at.y), size(width + px(10.), height * rows.len() as f32 + px(2.)));
            window.paint_quad(fill(Bounds::new(point(plate.origin.x - px(1.), plate.origin.y - px(1.)), size(plate.size.width + px(2.), plate.size.height + px(2.))), gpui::rgb(palette.line_strong)));
            window.paint_quad(fill(plate, gpui::rgb(palette.raised)));
            for (i, row) in rows.iter().enumerate() {
                let _ = row.paint(point(at.x, at.y + px(1.) + height * i as f32), height, window, cx);
            }
        }

        // The scroll bar: where this screenful is in the file, and where its problems are.
        if total > rows {
            let (track_top, track) = (bounds.top(), bounds.size.height);
            let span = (total + rows) as f32;
            let x = bounds.right() - px(SCROLL_BAR - 3.);
            for (line, error) in marks {
                let y = track_top + track * (line as f32 / span);
                window.paint_quad(fill(Bounds::new(point(bounds.right() - px(4.), y), size(px(4.), px(2.))), gpui::rgb(if error { palette.err } else { palette.warn })));
            }
            let thumb = (track * (rows as f32 / span)).max(px(28.));
            let y = track_top + (track - thumb) * (top / (total - 1).max(1) as f32).clamp(0., 1.);
            let mut bar = fill(Bounds::new(point(x, y), size(px(6.), thumb)), gpui::Rgba { a: if dragging { 0.34 } else { 0.18 }, ..gpui::rgb(palette.fg) });
            bar.corner_radii = gpui::Corners::all(px(3.));
            window.paint_quad(bar);
        }

        self.editor.update(cx, |ed, _| {
            ed.shown = shown;
            ed.bounds = Some(bounds);
            ed.line_height = height;
            ed.rows = rows;
            if !ed.reported {
                ed.reported = true;
                if let (Some(out), Some(start)) = (std::env::var_os("PADO_BENCH_OUT"), START.get()) {
                    let _ = std::fs::write(out, format!("{}", start.elapsed().as_millis()));
                }
            }
        });
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The list and the help go once the cursor has left where they were for.
        self.completion_check();
        let open: Vec<&std::path::Path> = self.tabs.paths().iter().map(|p| p.as_path()).collect();
        self.split.closed(if self.path.is_some() { &open } else { &[] });
        let review_tab = self.workspace.as_ref().and_then(|w| w.multibuffer.as_ref()).map(|m| m.hunk_rows().len());
        let review_active = self.review_active && review_tab.is_some();
        let review_body = review_active.then(|| self.review_tab_body(cx));
        let split_view = (self.path.is_some() && self.split.is_split() && !review_active).then(|| self.render_split(cx));
        // What the gutter's marks are counted from, for the status line.
        let line_base = self.path.as_deref().filter(|_| !review_active).and_then(|path| self.line_changes.base_of(path).cloned()).map(|base| (self.line_changes.count(), base));
        let wide = window.viewport_size().width;
        let board_space = self.workspace.as_ref().is_some_and(|w| w.open && matches!(w.view, workspace::View::Board | workspace::View::Settings | workspace::View::Agents));
        let chat_width = self.panel_width;
        if board_space { self.panel_width = (f32::from(wide) - 60.).max(300.); }
        let panel = self.render_workspace(cx);
        self.panel_width = chat_width;
        let rail = self.render_rail(cx);
        let finder = self.render_finder(cx);
        let onboarding = self.render_onboarding(cx);
        if onboarding.is_some() && !self.onboarding_focus.is_focused(window) {
            window.focus(&self.onboarding_focus);
        }
        // The review tab takes the keys when it comes to the front, and gives them back when it goes.
        if std::mem::take(&mut self.focus_review) && self.review_active && onboarding.is_none() {
            window.focus(&self.review_focus);
        } else if !self.review_active && self.review_focus.is_focused(window) {
            window.focus(&self.focus);
        }
        self.count_badges();
        let (done_badge, gate_badge) = (self.badge_done, self.badge_gates);
        let wide = window.viewport_size().width;
        let tall = window.viewport_size().height;
        // A newer Pado, signed (workspace::updater), for the status bar.
        let update_badge = self.workspace.as_ref().and_then(|w| match &w.update.state {
            workspace::updater::State::Available(m) => Some(i18n::tr!("editor.status.update.badge", version = m.version)),
            workspace::updater::State::Downloading(m) => Some(i18n::tr!("editor.status.update.downloading.badge", version = m.version)),
            workspace::updater::State::Ready(m, _) => Some(i18n::tr!("editor.status.update.ready.badge", version = m.version)),
            _ => None,
        });
        // What the agent is and may do, for the status bar.
        let agent = self.workspace.as_ref().map(|w| (w.agent.clone(), w.writable, !w.busy.is_empty()));
        let (line, col) = self.position(self.head);
        let here = self.problems.iter().find(|d| (d.line as usize..=d.end_line as usize).contains(&line)).map(|d| d.message.lines().next().unwrap_or_default().to_string());
        let breadcrumb = self.path.as_ref().map(|path| {
            self.tree.as_ref().and_then(|t| path.strip_prefix(t.root()).ok()).unwrap_or(path).to_string_lossy().replace('\\', "/").split('/').map(String::from).collect::<Vec<_>>()
        }).unwrap_or_default();
        let status = if self.note.is_empty() { here.as_deref().unwrap_or(i18n::t("editor.status.ready")) } else { &self.note };
        let position = i18n::tr!("editor.status.position", v = line + 1, v2 = col + 1);
        let selection_count = self.more.len() + 1;
        let closing = self.armed.clone();
        let overwriting = self.overwriting.clone().filter(|p| self.path.as_ref() == Some(p));
        let ai_prompt = self.ai_prompt.as_ref().map(|p| p.text.clone());
        // Only an edit by instruction gets the bar over the text. A line completion is drawn where
        // the cursor is: a bar that came and went with every suggestion moved the whole text
        // down and back up while typing.
        // A next-edit model's rewrite of the lines around the cursor is shown the same way.
        let preview = self.suggestion.as_ref().filter(|s| s.editing || s.target.is_some()).map(|s| {
            let range = s.target.clone().unwrap_or(s.stamp.range.clone());
            let len = self.text().len_chars();
            (s.editing, self.text().slice(range.start.min(len)..range.end.min(len)).to_string(), s.replacement.clone())
        });
        let prefs = theme::editor_prefs();
        let blame = if prefs.line_blame {
            self.git_info.as_ref().filter(|i| self.path.as_ref()==Some(&i.path) && i.epoch==self.buffer.revision() && i.line==line).and_then(|i| i.blame.as_ref()).map(|c| format!("{} · {}", c.author, c.summary))
        } else {
            None
        };
        let history = self.git_info.as_ref().map(|i| i.history.clone()).unwrap_or_default();
        let history_patch = self.history_patch.clone();
        let current = self.path.clone();
        let is_current = |p: &std::path::Path| current.as_deref().is_some_and(|c| pado_lsp::same_file(c, p));
        let tabs: Vec<(usize, String, bool, bool)> = self
            .tabs
            .paths()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut label = file_name(p);
                if self.tabs.paths().iter().filter(|other| file_name(other).eq_ignore_ascii_case(&label)).count() > 1 {
                    let parent = p.parent().unwrap_or(p);
                    let parent = self.tree.as_ref().and_then(|t| parent.strip_prefix(t.root()).ok()).unwrap_or(parent);
                    label = format!("{label} — {}", parent.display());
                }
                (i, label, is_current(p) && !self.review_active, if is_current(p) { self.buffer.dirty() } else { self.parked.get(p).is_some_and(|d| d.buffer.dirty()) })
            })
            .collect();
        let p = ui::pal();
        let c = ui::c;
        let kinds: Vec<String> = self.tabs.paths().iter().map(|path| file_name(path)).collect();
        // GPUI clips overflow without drawing a scrollbar; the wheel handler moves the tabs.
        let tab_row = div().id("editor-tabs").h(px(38.)).flex_none().min_w(px(0.)).flex().flex_row().items_end().gap(px(2.)).px(px(8.)).border_b_1().border_color(c(p.line)).overflow_x_scroll().track_scroll(&self.tab_scroll).on_scroll_wheel(cx.listener(Self::tab_wheel)).text_size(px(12.5)).children(tabs.into_iter().map(|(i, name, active, dirty)| {
            div()
                .id(("editor-tab", i))
                .h(px(32.))
                .flex_none()
                .relative()
                .pl(px(10.))
                .pr(px(5.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .rounded_t(px(8.))
                .when(active, |v| v.bg(c(p.raised)))
                .text_color(c(if active { p.fg } else { p.fg3 }))
                .hover(move |style| style.text_color(c(if active { p.fg } else { p.fg2 })))
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.tab_click(i, cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| { this.close_tab(i, cx); cx.stop_propagation(); }))
                .child(ui::file_icon(&kinds[i]))
                .child(div().max_w(px(260.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                // An unsaved file shows a dot where its close button is; pressing it still closes.
                .child(div().id(("close-tab", i)).group("icon-button").w(px(22.)).h(px(22.)).flex().items_center().justify_center().rounded(px(5.)).hover(move |style| style.bg(c(p.hover)))
                    .child(if dirty { div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(c(p.fg2)).into_any_element() } else { ui::icon("x", 13., p.fg3).group_hover("icon-button", move |style| style.text_color(c(p.fg))).into_any_element() })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_tab(i, cx);
                            cx.stop_propagation();
                        }),
                    ))
                // The open tab is underlined in the accent.
                .when(active, |v| v.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(c(p.accent))))
        })).when_some(review_tab, |row, hunks| {
            let active = review_active;
            row.child(div().id("review-tab-head").h(px(32.)).flex_none().relative().pl(px(10.)).pr(px(5.)).flex().flex_row().items_center().gap(px(6.)).rounded_t(px(8.))
                .when(active, |v| v.bg(c(p.raised)))
                .text_color(c(if active { p.fg } else { p.fg3 }))
                .hover(move |style| style.text_color(c(if active { p.fg } else { p.fg2 })))
                .cursor(CursorStyle::PointingHand)
                .tooltip(ui::tip(i18n::t("review.center.tip")))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.show_review_tab(cx)))
                .child(ui::icon("git-compare-arrows", 14., if active { p.accent } else { p.fg3 }))
                .child(div().whitespace_nowrap().child(i18n::tr!("review.center.title", n = hunks)))
                .child(div().id("close-review-tab").group("icon-button").w(px(22.)).h(px(22.)).flex().items_center().justify_center().rounded(px(5.)).hover(move |style| style.bg(c(p.hover)))
                    .child(ui::icon("x", 13., p.fg3).group_hover("icon-button", move |style| style.text_color(c(p.fg))))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(w) = this.workspace.as_mut() {
                            w.close_multibuffer();
                        }
                        this.review_active = false;
                        window.focus(&this.focus);
                        cx.notify();
                    })))
                .when(active, |v| v.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(c(p.accent)))))
        });
        let rows = if self.sidebar && !board_space { self.tree.as_ref().map(|t| (file_name(t.root()), t.rows())) } else { None };
        // The explorer header's buttons: as many as fit beside the folder's name, the rest under "⋯".
        let mut tree_actions = vec![("tree-new-file", i18n::t("editor.tree.new_file.btn"), i18n::t("editor.tree.new_file.tip"))];
        if self.path.is_some() {
            tree_actions.push(("tree-rename-file", i18n::t("editor.tree.rename.btn"), i18n::t("editor.tree.rename.tip")));
            tree_actions.push(("tree-delete-file", i18n::t("common.delete.btn"), i18n::t("editor.tree.delete.tip")));
        }
        tree_actions.push(("tree-view", if self.structure_view { i18n::t("editor.tree.structure.btn") } else { i18n::t("editor.tree.files.btn") }, i18n::t("editor.tree.view.tip")));
        // The header's padding, and a little of the folder's name always shown.
        let tree_room = self.side_width - 22. - 56.;
        let tree_shown = ui::fitting(&tree_actions.iter().map(|(_, label, _)| ui::ghost_width(label)).collect::<Vec<_>>(), tree_room, 6., ui::ghost_width("⋯"));
        let side = rows.map(|(root, rows)| {
            ui::panel()
                .id("tree")
                .w(px(self.side_width))
                .h_full()
                .flex_none()
                .text_size(px(12.5))
                .relative()
                .child(ui::panel_header().child(ui::panel_title(root))
                    .child(div().flex_1())
                    .children(tree_actions[..tree_shown].iter().map(|&(id, label, tip)| ui::ghost(id, label).tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.tree_action(id, window, cx)))))
                    .when(tree_shown < tree_actions.len(), |v| v.child(ui::ghost("tree-more", "⋯").when(self.tree_more, |v| v.bg(c(p.raised))).tooltip(ui::tip(i18n::t("editor.tree.more.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.tree_more = !this.tree_more; cx.notify(); })))))
                .child(div().id("tree-rows").flex_1().min_h(px(0.)).overflow_y_scroll().px(px(6.)).pb(px(8.)).children(rows.into_iter().map(|row| {
                    // A folder with more than the tree shows says so, and where the rest are found.
                    if row.left_out > 0 {
                        return div().id(SharedString::from(format!("tree-more:{}", row.path.display())))
                            .h(px(26.)).pl(px(2. + 12. * row.depth as f32 + 19.)).pr(px(8.)).flex().items_center()
                            .rounded(px(ui::ITEM_RADIUS)).text_size(px(11.5)).text_color(c(p.fg3))
                            .hover(move |style| style.bg(c(p.hover)).text_color(c(p.fg2)))
                            .cursor(CursorStyle::PointingHand)
                            .tooltip(ui::tip_owned(i18n::tr!("editor.tree.left_out.tip", limit = pado_editor::workspace::FOLDER_SHOWN)))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.quick_open(&QuickOpen, window, cx)))
                            .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("editor.tree.left_out", n = row.left_out)));
                    }
                    let (path, folder, shown) = (row.path.clone(), row.folder, is_current(&row.path));
                    let display_name = if self.structure_view && folder {
                        match row.name.as_str() { "src" => i18n::t("editor.tree.src"), "tests" | "test" | "__tests__" => i18n::t("editor.tree.tests"), "public" | "assets" | "res" => i18n::t("editor.tree.resources"), "build" | "dist" | "target" => i18n::t("editor.tree.build"), _ => &row.name }.to_string()
                    } else { row.name.clone() };
                    // What git says of the file colours its name and puts a letter at the end.
                    let change = match row.change { Some(Change::Modified) => Some(("M", p.warn)), Some(Change::Added) => Some(("A", p.ok)), Some(Change::Conflict) => Some(("!", p.err)), None => None };
                    div().id(SharedString::from(format!("tree-row:{}", row.path.display())))
                        .relative()
                        .children((0..row.depth).map(|depth| div().absolute().left(px(9. + 12. * depth as f32)).top_0().bottom_0().w(px(1.)).bg(c(p.line))))
                        .h(px(26.))
                        .pl(px(2. + 12. * row.depth as f32))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .rounded(px(ui::ITEM_RADIUS))
                        .when(shown, |v| v.bg(c(p.raised)))
                        .hover(move |style| style.bg(c(if shown { p.raised } else { p.hover })))
                        .text_color(c(change.map(|(_, color)| color).unwrap_or(if shown { p.fg } else { p.fg2 })))
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.tree_click(path.clone(), folder, cx)))
                        .child(div().w(px(14.)).flex_none().flex().justify_center().when(row.folder, |v| v.child(ui::icon(if row.open { "chevron-down" } else { "chevron-right" }, 14., p.fg3))))
                        .child(if row.folder { div().w(px(18.)).flex_none().flex().justify_center().child(ui::icon(if row.open { "folder-open" } else { "folder" }, 14., p.fg3)) } else { ui::file_icon(&row.name) })
                        .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(display_name))
                        .when_some(change, |v, (letter, color)| v.child(div().flex_none().font(font(ui::MONO)).text_size(px(10.)).text_color(c(color)).child(letter)))
                })))
                // What did not fit, as a list under the "⋯".
                .when(self.tree_more && tree_shown < tree_actions.len(), |v| v.child(div().absolute().top(px(36.)).right(px(8.)).min_w(px(140.)).p(px(4.)).flex().flex_col().gap(px(2.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).shadow_md().occlude()
                    .children(tree_actions[tree_shown..].iter().map(|&(id, label, tip)| ui::ghost(id, label).w_full().tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.tree_action(id, window, cx)))))))
        });
        // The window has no system title bar: this row is one, with the mark, the folder, the
        // panel switches and the window's own buttons.
        let project = self.tree.as_ref().map(|t| file_name(t.root()));
        let control = |id: &'static str, name: &'static str, size: f32, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            div().id(id).group("window-control").w(px(46.)).h_full().flex().items_center().justify_center().window_control_area(area)
                .hover(move |style| style.bg(c(if close { 0xc42b1c } else { p.hover })))
                .child(ui::icon(name, size, p.fg2).group_hover("window-control", move |style| style.text_color(c(if close { 0xffffff } else { p.fg }))))
        };
        let titlebar = div().h(px(44.)).flex_none().relative().flex().items_center()
            .child(div().h_full().pl(px(14.)).pr(px(10.)).flex().items_center().gap(px(8.)).window_control_area(WindowControlArea::Drag)
                .child(ui::brand_mark(20.))
                .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.accent)).child("Pado")))
            .child(div().id("project-button").h(px(28.)).flex_none().flex().items_center().gap(px(6.)).px(px(10.)).rounded(px(ui::CONTROL_RADIUS)).text_color(c(p.fg2))
                .hover(move |style| style.bg(c(p.hover)).text_color(c(p.fg)))
                .active(move |style| style.bg(c(p.raised)))
                .cursor(CursorStyle::PointingHand)
                .child(ui::icon("folder-open", 14., p.fg3))
                .child(project.clone().unwrap_or_else(|| i18n::t("editor.title.open_folder").into()))
                .tooltip(ui::tip(i18n::t("editor.title.open_folder")))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::open_project)))
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(div().id("quick-search").w(px(280.)).flex_shrink().min_w(px(40.)).h(px(28.)).flex().items_center().gap(px(8.)).pl(px(10.)).pr(px(6.)).rounded(px(ui::CONTROL_RADIUS)).bg(c(p.panel)).border_1().border_color(c(p.line)).text_size(px(12.5)).text_color(c(p.fg3))
                .hover(move |style| style.border_color(c(p.line_strong)).text_color(c(p.fg2)))
                .active(move |style| style.bg(c(p.raised)))
                .cursor(CursorStyle::PointingHand)
                .tooltip(ui::tip(i18n::t("editor.title.find.tip")))
                .child(ui::icon("search", 14., p.fg3))
                .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::t("editor.title.find")))
                .child(ui::kbd("Ctrl P"))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.quick_open(&QuickOpen, window, cx))))
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(div().flex().pr(px(8.))
                .child(ui::icon_button("toggle-terminal", "panel-bottom", 16., self.terminal_open).tooltip(ui::tip(i18n::t("editor.title.terminal.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.toggle_terminal(&ToggleTerminal, window, cx);
                }))))
            // A hairline between what is the window's and what is the app's.
            .child(div().w(px(1.)).h(px(16.)).flex_none().mr(px(4.)).bg(c(p.line)))
            .child(control("window-min", "minus", 15., WindowControlArea::Min))
            .child(control("window-max", if window.is_maximized() { "copy" } else { "square" }, 12., WindowControlArea::Max))
            .child(control("window-close", "x", 16., WindowControlArea::Close));
        let has_side = side.is_some();
        let has_panel = panel.is_some();
        let terminal_panel = self.terminal_panel(window, cx);
        let splitter = |which: u8| {
            div().id(("splitter", which as usize)).w(px(ui::GAP)).h_full().flex_none().cursor(CursorStyle::ResizeLeftRight).flex().items_center().justify_center()
                .child(div().w(px(2.)).h(px(64.)).rounded(px(1.)).when(self.resizing == which, |v| v.bg(c(p.fg4))))
                .hover(move |style| style.bg(c(p.line)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { this.resizing = which; cx.stop_propagation(); cx.notify(); }))
        };
        let (left_gap, right_gap) = (has_side.then(|| splitter(1)), (has_panel && !board_space).then(|| splitter(2)));
        let shortcut = |what: &'static str, keys: &[&'static str]| div().flex().items_center().gap(px(18.)).child(div().w(px(120.)).flex().justify_end().child(what)).child(div().w(px(120.)).flex().gap(px(4.)).children(keys.iter().map(|k| ui::kbd(*k))));
        div().size_full().relative().on_action(cx.listener(Self::quit)).on_action(cx.listener(Self::quick_open)).on_action(cx.listener(Self::command_palette))
        // Here rather than on the code, so Ctrl+/ also closes the sheet from the box under it.
        .on_action(cx.listener(Self::toggle_model_picker))
        .on_action(cx.listener(Self::find_text))
        .on_action(cx.listener(Self::find_folder))
        .on_action(cx.listener(Self::replace_text))
        .on_action(cx.listener(Self::find_next))
        .on_action(cx.listener(Self::find_previous)).on_action(cx.listener(Self::focus_agent))
        .on_action(cx.listener(Self::toggle_terminal))
        // A gap between panels being dragged: the pointer may be anywhere in the window meanwhile.
        .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
            // A drag on the chart turns or shifts it by how far the pointer went since the last move.
            if let Some(w) = this.workspace.as_mut() {
                if let Some((x, y)) = w.chart_drag {
                    if e.pressed_button == Some(MouseButton::Left) {
                        let (nx, ny) = (f32::from(e.position.x), f32::from(e.position.y));
                        w.chart_turn(nx - x, ny - y);
                        w.chart_drag = Some((nx, ny));
                    } else {
                        w.chart_drag = None;
                    }
                    cx.notify();
                    return;
                }
            }
            match this.resizing {
                1 => this.side_width = (f32::from(e.position.x) - 48.).clamp(170., 520.),
                2 => this.panel_width = (f32::from(wide - e.position.x) - ui::GAP * 2.).clamp(300., 720.),
                // The terminal's top edge follows the pointer; the status bar is under it.
                3 => this.terminal_height = (f32::from(tall - e.position.y) - 28. - ui::GAP).clamp(120., (f32::from(tall) - 220.).max(120.)),
                _ => return,
            }
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut().filter(|w| w.chart_drag.is_some()) {
                w.chart_drag = None;
                cx.notify();
            }
            if this.resizing != 0 { this.resizing = 0; cx.notify(); }
        }))
        .font(font(ui::UI)).text_size(px(13.)).flex().flex_col().bg(c(p.window)).text_color(c(p.fg)).child(titlebar).child(
        div().flex_1().min_h(px(0.)).flex().flex_row().pr(px(ui::GAP)).child(rail).child(
        div().flex_1().min_w(px(0.)).h_full().flex().flex_row().children(side).children(left_gap).child(
        // The editor, and under it the terminal while it is shown.
        // Hidden last: `flex()` after `hidden()` would show it again, as a sliver beside the wide board.
        div().flex_1().min_w(px(0.)).h_full().flex().flex_col().gap(px(ui::GAP)).when(board_space, |v| v.hidden()).child(
        ui::panel()
            .flex_1()
            .min_h(px(0.))
            .when(!self.tabs.paths().is_empty() || review_tab.is_some(), |view| view.child(tab_row))
            .when_some(closing, |view, path| view.child(
                div().h(px(40.)).flex_none().px(px(12.)).flex().items_center().gap(px(8.)).bg(c(p.warn_bg)).border_b_1().border_color(c(p.warn_line)).text_size(px(12.5)).text_color(c(p.warn))
                    .child(div().flex_1().min_w(px(0.)).text_ellipsis().child(i18n::tr!("editor.close.unsaved_bar", file_name = file_name(&path))))
                    .child(ui::secondary("cancel-close", i18n::t("editor.close.keep.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.armed = None; this.note = "".into(); cx.notify(); })))
                    .child(ui::destructive("discard-close", i18n::t("editor.close.discard.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(index) = this.tabs.position(&path) { this.finish_close(index, cx); } })))
            ))
            .when_some(overwriting, |view, path| view.child(
                div().h(px(40.)).flex_none().px(px(12.)).flex().items_center().gap(px(8.)).bg(c(p.warn_bg)).border_b_1().border_color(c(p.warn_line)).text_size(px(12.5)).text_color(c(p.warn))
                    .child(div().flex_1().min_w(px(0.)).text_ellipsis().child(i18n::tr!("editor.save.changed_outside_bar", file_name = file_name(&path))))
                    .child(ui::secondary("keep-editing", i18n::t("editor.close.keep.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.overwriting = None; this.note = "".into(); cx.notify(); })))
                    .child(ui::secondary("read-disk", i18n::t("editor.save.read_disk.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        this.overwriting = None;
                        if let (true, Some(now)) = (this.path.as_ref() == Some(&path), disk::modified(&path)) { this.read_again(path.clone(), now, cx); }
                    })))
                    .child(ui::destructive("overwrite-disk", i18n::t("editor.save.overwrite.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.save_file(true, cx))))
            ))
            .when(self.path.is_some() && !review_active, |view| {
                let last = breadcrumb.len().saturating_sub(1);
                view.child(div().h(px(32.)).flex_none().pl(px(16.)).pr(px(8.)).flex().items_center().gap(px(4.)).bg(c(p.raised)).border_b_1().border_color(c(p.line))
                    .child(div().flex_1().min_w(px(0.)).flex().items_center().gap(px(7.)).text_size(px(12.)).text_color(c(p.fg3)).overflow_hidden().whitespace_nowrap()
                        .children(breadcrumb.into_iter().enumerate().flat_map(|(i, part)| {
                            let part = div().flex_none().when(i == last, |v| v.text_color(c(p.fg2))).child(part);
                            if i == 0 { vec![part] } else { vec![div().flex_none().text_color(c(p.fg4)).child("›"), part] }
                        })))
                    .child(ui::icon_button("context-agent", "sparkles", 14., false).tooltip(ui::tip(i18n::t("editor.context.attach.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.attach_current_file(window, cx))))
                    .child(ui::icon_button("context-terminal", "terminal", 14., self.terminal_open).tooltip(ui::tip(i18n::t("editor.context.terminal.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.toggle_terminal(&ToggleTerminal, window, cx))))
                    .child(ui::icon_button("context-check", "check", 14., false).tooltip(ui::tip(i18n::t("editor.context.check.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { if let Some(w) = this.workspace.as_mut() { w.open = true; w.view = workspace::View::Board; w.typing = false; } window.focus(&this.native_input_focus); cx.notify(); })))
                    .child(ui::icon_button("context-review", "git-compare-arrows", 14., false).tooltip(ui::tip(i18n::t("ui.view.review"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.open = true; w.view = workspace::View::Review; w.request_review(); } cx.notify(); }))))
            })
            .when(self.history_open, |view| view.child(div().h(px(200.)).flex_none().flex().flex_col().bg(c(p.sunken)).border_b_1().border_color(c(p.line)).px(px(16.)).py(px(8.)).gap(px(6.)).text_size(px(12.))
                .child(div().flex().items_center().justify_between().text_color(c(p.fg3)).child(i18n::t("editor.history.title")).child(ui::icon_button("close-history", "x", 14., false).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx| {this.history_open=false;cx.notify();}))))
                .child(div().id("file-history").flex_1().min_h(px(0.)).overflow_y_scroll().font(font(ui::MONO)).text_color(c(p.fg2))
                    .when_some(history_patch, |view, patch| view.child(patch))
                    .when(self.history_patch.is_none(), |view| view.children(history.into_iter().enumerate().map(|(i,c2)| div().id(("history-commit",i)).px(px(6.)).py(px(3.)).rounded(px(5.)).cursor(CursorStyle::PointingHand).hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).child(format!("{}  {} · {}",c2.sha.chars().take(8).collect::<String>(),c2.author,c2.summary)).on_mouse_down(MouseButton::Left,cx.listener(move |this,_,_,cx| this.show_commit(c2.sha.clone(),cx)))))))))
            .when_some(ai_prompt, |view, text| view.child(div().px(px(16.)).py(px(10.)).flex_none().bg(c(p.raised)).border_b_1().border_color(c(p.line)).child(div().flex().items_center().gap(px(8.)).child(ui::icon("sparkles", 14., p.fg3)).child(format!("{}▏", text))).child(div().mt(px(6.)).text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::t("editor.ai.edit_prompt")))))
            .children(self.lsp_install_card(cx).filter(|_| !review_active))
            .when_some(preview, |view, (editing, before, after)| view.child(div().id("ai-preview").max_h(px(200.)).overflow_y_scroll().flex_none().px(px(16.)).py(px(8.)).bg(c(p.sunken)).border_b_1().border_color(c(p.line)).text_size(px(12.))
                .child(div().text_color(c(p.fg3)).child(if editing { i18n::t("editor.ai.edit_preview") } else { i18n::t("editor.ai.completion_preview") }))
                .when(editing && !before.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_color(c(p.err)).child(before)))
                .child(div().font(font(ui::MONO)).text_color(c(p.ok)).child(if after.is_empty() { i18n::t("editor.ai.delete_selection").to_string() } else { after }))))
            .children(review_body)
            .when(!review_active, |view| view.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .key_context("Editor")
                    .track_focus(&self.focus)
                    .cursor(CursorStyle::IBeam)
                    .font(font(ui::MONO))
                    .text_size(px(prefs.font_size))
                    .line_height(px(prefs.line_height))
                    .on_action(cx.listener(Self::backspace))
                    .on_action(cx.listener(Self::request_completion))
                    .on_action(cx.listener(Self::show_completions))
                    .on_action(cx.listener(Self::accept_word))
                    .on_action(cx.listener(Self::accept_line))
                    .on_action(cx.listener(Self::suggest_longer))
                    .on_action(cx.listener(Self::inline_edit))
                    .on_action(cx.listener(Self::file_history))
                    .on_action(cx.listener(Self::delete))
                    .on_action(cx.listener(Self::enter)).on_action(cx.listener(Self::newline))
                    .on_action(cx.listener(Self::go_to_bracket))
                    .on_action(cx.listener(Self::new_file))
                    .on_action(cx.listener(Self::rename_file))
                    .on_action(cx.listener(Self::delete_file))
                    .on_action(cx.listener(Self::tab))
                    .on_action(cx.listener(Self::snippet_back_action))
                    .on_action(cx.listener(Self::left))
                    .on_action(cx.listener(Self::right))
                    .on_action(cx.listener(Self::up))
                    .on_action(cx.listener(Self::down))
                    .on_action(cx.listener(Self::select_left))
                    .on_action(cx.listener(Self::select_right))
                    .on_action(cx.listener(Self::word_left))
                    .on_action(cx.listener(Self::word_right))
                    .on_action(cx.listener(Self::select_word_left))
                    .on_action(cx.listener(Self::select_word_right))
                    .on_action(cx.listener(Self::delete_word_left))
                    .on_action(cx.listener(Self::delete_word_right))
                    .on_action(cx.listener(Self::toggle_comment))
                    .on_action(cx.listener(Self::fold))
                    .on_action(cx.listener(Self::unfold))
                    .on_action(cx.listener(Self::fold_all))
                    .on_action(cx.listener(Self::unfold_all))
                    .on_action(cx.listener(Self::split_editor))
                    .on_action(cx.listener(Self::focus_left_pane))
                    .on_action(cx.listener(Self::focus_right_pane))
                    .on_action(cx.listener(Self::select_up))
                    .on_action(cx.listener(Self::select_down))
                    .on_action(cx.listener(Self::page_up))
                    .on_action(cx.listener(Self::page_down))
                    .on_action(cx.listener(Self::home))
                    .on_action(cx.listener(Self::end))
                    .on_action(cx.listener(Self::doc_start))
                    .on_action(cx.listener(Self::doc_end))
                    .on_action(cx.listener(Self::select_doc_start))
                    .on_action(cx.listener(Self::select_doc_end))
                    .on_action(cx.listener(Self::select_home))
                    .on_action(cx.listener(Self::select_end))
                    .on_action(cx.listener(Self::select_all))
                    .on_action(cx.listener(Self::copy))
                    .on_action(cx.listener(Self::cut))
                    .on_action(cx.listener(Self::paste))
                    .on_action(cx.listener(Self::go_to_definition))
                    .on_action(cx.listener(Self::find_references))
                    .on_action(cx.listener(Self::describe))
                    .on_action(cx.listener(Self::go_back))
                    .on_action(cx.listener(Self::move_line_up))
                    .on_action(cx.listener(Self::move_line_down))
                    .on_action(cx.listener(Self::copy_line_down))
                    .on_action(cx.listener(Self::delete_line))
                    .on_action(cx.listener(Self::cursor_above))
                    .on_action(cx.listener(Self::cursor_below))
                    .on_action(cx.listener(Self::select_next))
                    .on_action(cx.listener(Self::one_cursor))
                    .on_action(cx.listener(Self::open_settings))
                    .on_action(cx.listener(Self::toggle_board))
                    .on_action(cx.listener(Self::toggle_review))
                    .on_action(cx.listener(Self::start_sample_action))
                    .on_action(cx.listener(Self::next_change))
                    .on_action(cx.listener(Self::prev_change))
                    .on_action(cx.listener(Self::next_tab))
                    .on_action(cx.listener(Self::prev_tab))
                    .on_action(cx.listener(Self::close_active))
                    .on_action(cx.listener(Self::toggle_sidebar))
                    .on_action(cx.listener(Self::undo))
                    .on_action(cx.listener(Self::redo))
                    .on_action(cx.listener(Self::save))
                    .on_action(cx.listener(Self::open))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_scroll_wheel(cx.listener(Self::wheel))
                    .when(self.path.is_some() && !self.split.is_split(), |view| view.child(Lines { editor: cx.entity() }))
                    .children(split_view)
                    .children(self.completion_overlay(window, cx))
                    .when(self.path.is_none(), |view| view.font(font(ui::UI)).cursor(CursorStyle::Arrow).items_center().justify_center().gap(px(18.))
                        // The mark, faint: the seal too.
                        .child(ui::mark(72., p.line_strong, theme::blend(theme::SEAL, p.panel, 0.35)))
                        .child(div().text_size(px(14.)).text_color(c(p.fg2)).child(i18n::t("editor.empty.tagline")))
                        .child(div().flex().flex_col().gap(px(8.)).text_size(px(12.5)).text_color(c(p.fg3))
                            .child(shortcut(i18n::t("editor.title.find"), &["Ctrl", "P"]))
                            .child(shortcut(i18n::t("editor.empty.ask_agent"), &["Ctrl", "L"]))
                            .child(shortcut(i18n::t("editor.empty.pick_model"), &["Ctrl", "/"]))
                            .child(shortcut(i18n::t("editor.empty.save"), &["Ctrl", "S"])))
                        // The two ways in, as things to press: nobody has to know a key first.
                        .child(div().flex().gap(px(8.)).pt(px(6.))
                            .child(ui::primary("empty-open-folder", i18n::t("editor.title.open_folder")).on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| { cx.stop_propagation(); this.open_project(e, window, cx); })))
                            .child(ui::secondary("empty-open-file", i18n::t("editor.empty.open_file.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.open(&Open, window, cx); }))))
                        // A first turn on something that can't be harmed, for whoever has no folder in mind yet.
                        .child(ui::ghost("empty-sample", i18n::t("settings.sample.btn")).tooltip(ui::tip(i18n::t("settings.sample.desc"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.start_sample(window, cx); })))),
            )),
        ).children(terminal_panel)).children(right_gap).children(panel))).child(
            div().h(px(28.)).flex_none().px(px(14.)).flex().items_center().gap(px(16.)).text_size(px(12.)).text_color(c(p.fg3))
                .child(div().flex_1().min_w(px(0.)).flex().items_center().gap(px(6.)).child(ui::dot(if here.is_some() { p.warn } else { p.ok })).child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(status.to_string())))
                // Who last changed the line gives way first when the window is narrow; where the cursor is never does.
                .when_some(blame, |view, text| view.child(div().max_w(px(300.)).min_w(px(0.)).flex_shrink().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(c(p.fg4)).child(text)))
                // How many lines the gutter marks, and against what.
                .when_some(line_base, |view, (n, base)| {
                    let (text, tip) = match base {
                        line_changes::Base::Turn(title) => (i18n::tr!("editor.status.changes_turn", n = n), i18n::tr!("editor.status.changes_turn.tip", title = title)),
                        line_changes::Base::Commit => (i18n::tr!("editor.status.changes_commit", n = n), i18n::t("editor.status.changes_commit.tip").to_string()),
                    };
                    view.child(div().id("status-changes").flex_none().text_color(c(p.fg3)).child(text).tooltip(ui::tip_owned(tip)))
                })
                .child(div().flex_none().text_color(c(if self.problems.is_empty() { p.fg3 } else { p.warn })).child(i18n::tr!("editor.status.problems", n = self.problems.len())))
                .when(selection_count > 1, |view| view.child(div().flex_none().child(i18n::tr!("editor.status.cursors", selection_count = selection_count))))
                // The agent kept for longer suggestions is a running program: said while it runs.
                .when_some(self.ai_longer.as_ref().filter(|a| a.alive()).map(|a| i18n::tr!("editor.status.longer", label = a.label, shown = ai::provider::stats::get(ai::provider::stats::LONGER).shown)), |view, text| view.child(div().flex_none().text_color(c(p.fg4)).child(text)))
                // What happened while the tasks were not in view: badges, in the window only.
                .when(done_badge.0 + done_badge.1 > 0, |view| view.child(status_badge("status-badge-done", i18n::tr!("editor.status.badge.done", n = done_badge.0 + done_badge.1), p.ok).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.badge_done = (0, 0); this.focus_agent(&FocusAgent, window, cx); }))))
                .when(pado_core::net::offline(), |view| view.child(status_badge("status-badge-offline", i18n::t("editor.status.offline.badge").into(), p.warn).tooltip(ui::tip(i18n::t("editor.status.offline.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.show_settings(settings_meta::Category::General.index()); } cx.notify(); }))))
                // A press asks before downloading, and again before installing.
                .when_some(update_badge, |view, text| view.child(status_badge("status-badge-update", text, p.ok).tooltip(ui::tip(i18n::t("editor.status.update.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.update_pressed(window, cx)))))
                .when(gate_badge.1 && gate_badge.0 > 0, |view| view.child(status_badge("status-badge-gate", i18n::tr!("editor.status.badge.gate", n = gate_badge.0), p.warn).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus_agent(&FocusAgent, window, cx)))))
                .child(div().flex_none().child(position))
                .child(div().flex_none().child(if self.crlf { "CRLF" } else { "LF" }))
                .child(div().flex_none().child("UTF-8"))
                // Which agent, what it may do, and whether it is at work; a press goes to it.
                .when_some(agent, |view, (name, writable, busy)| view.child(div().id("status-agent").flex_none().h(px(22.)).px(px(8.)).flex().items_center().gap(px(6.)).rounded(px(ui::ITEM_RADIUS)).text_color(c(p.fg2))
                    .hover(move |style| style.bg(c(p.hover)).text_color(c(p.fg)))
                    .cursor(CursorStyle::PointingHand)
                    .child(if busy { ui::wave(16., 11.).into_any_element() } else { ui::dot(p.fg4).into_any_element() })
                    .child(format!("{} · {}{}", crate::acp::label(&name), if writable { i18n::t("ui.access.write.btn") } else { i18n::t("ui.access.read.btn") }, if busy { i18n::t("editor.status.working") } else { "" }))
                    .tooltip(ui::tip(i18n::t("editor.status.agent.tip")))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus_agent(&FocusAgent, window, cx))))),
        )
        .children(finder)
        .children(onboarding)
    }
}

/// A count in the status bar that takes the user to what it counts.
fn status_badge(id: &'static str, text: String, color: u32) -> gpui::Stateful<gpui::Div> {
    let p = ui::pal();
    div().id(id).flex_none().h(px(20.)).px(px(7.)).flex().items_center().gap(px(5.)).rounded(px(ui::ITEM_RADIUS)).bg(ui::c(theme::blend(color, p.panel, 0.14))).text_color(ui::c(color)).cursor(CursorStyle::PointingHand)
        .child(ui::dot(color))
        .child(text)
}

impl Editor {
    /// Counts the tasks that finished since the last frame, by the badge settings, and clears
    /// the count once the tasks are in view.
    fn count_badges(&mut self) {
        let Some(w) = self.workspace.as_ref() else { return };
        let busy: Vec<String> = w.busy.keys().cloned().collect();
        let ended: Vec<&String> = self.badge_busy.iter().filter(|id| !busy.contains(id)).collect();
        if !ended.is_empty() {
            let data = &w.host.data;
            let mine = ended.iter().filter(|id| w.selected.as_deref() == Some(id.as_str())).count();
            let others = ended.len() - mine;
            if workspace::settings::notify(data, workspace::settings::NOTIFY_KEYS[0].0) {
                self.badge_done.0 += mine;
            }
            if workspace::settings::notify(data, workspace::settings::NOTIFY_KEYS[2].0) {
                self.badge_done.1 += others;
            }
        }
        if w.open && w.view == workspace::View::Tasks {
            self.badge_done = (0, 0);
        }
        let gates = w.gate_asks().len();
        if gates != self.badge_gates.0 {
            self.badge_gates = (gates, gates > 0 && workspace::settings::notify(&w.host.data, workspace::settings::NOTIFY_KEYS[1].0));
        }
        self.badge_busy = busy;
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Every key the window answers, and where (the context): the onboarding card and the palette
/// show keys from here.
fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("backspace", Backspace, Some("NativePrompt")),
        KeyBinding::new("delete", Delete, Some("NativePrompt")),
        KeyBinding::new("enter", Enter, Some("NativePrompt")),
        KeyBinding::new("shift-enter", Newline, Some("NativePrompt")),
        KeyBinding::new("left", Left, Some("NativePrompt")),
        KeyBinding::new("right", Right, Some("NativePrompt")),
        KeyBinding::new("up", Up, Some("NativePrompt")),
        KeyBinding::new("down", Down, Some("NativePrompt")),
        KeyBinding::new("ctrl-a", SelectAll, Some("NativePrompt")),
        KeyBinding::new("ctrl-c", Copy, Some("NativePrompt")),
        KeyBinding::new("ctrl-v", Paste, Some("NativePrompt")),
        KeyBinding::new("escape", OneCursor, Some("NativePrompt")),
        KeyBinding::new("enter", Enter, Some("Onboarding")),
        KeyBinding::new("escape", OneCursor, Some("Onboarding")),
        KeyBinding::new("backspace", Backspace, Some("Editor")),
        KeyBinding::new("delete", Delete, Some("Editor")),
        KeyBinding::new("enter", Enter, Some("Editor")),
        KeyBinding::new("shift-enter", Newline, Some("Editor")),
        KeyBinding::new("tab", Tab, Some("Editor")),
        KeyBinding::new("shift-tab", SnippetBack, Some("Editor")),
        KeyBinding::new("left", Left, Some("Editor")),
        KeyBinding::new("right", Right, Some("Editor")),
        KeyBinding::new("up", Up, Some("Editor")),
        KeyBinding::new("down", Down, Some("Editor")),
        KeyBinding::new("shift-left", SelectLeft, Some("Editor")),
        KeyBinding::new("shift-right", SelectRight, Some("Editor")),
        KeyBinding::new("shift-up", SelectUp, Some("Editor")),
        KeyBinding::new("shift-down", SelectDown, Some("Editor")),
        KeyBinding::new("pageup", PageUp, Some("Editor")),
        KeyBinding::new("pagedown", PageDown, Some("Editor")),
        KeyBinding::new("home", Home, Some("Editor")),
        KeyBinding::new("end", End, Some("Editor")),
        KeyBinding::new("shift-home", SelectHome, Some("Editor")),
        KeyBinding::new("shift-end", SelectEnd, Some("Editor")),
        KeyBinding::new("ctrl-home", DocStart, Some("Editor")),
        KeyBinding::new("ctrl-end", DocEnd, Some("Editor")),
        KeyBinding::new("ctrl-shift-home", SelectDocStart, Some("Editor")),
        KeyBinding::new("ctrl-shift-end", SelectDocEnd, Some("Editor")),
        KeyBinding::new("ctrl-a", SelectAll, Some("Editor")),
        KeyBinding::new("ctrl-c", Copy, Some("Editor")),
        KeyBinding::new("ctrl-x", Cut, Some("Editor")),
        KeyBinding::new("ctrl-v", Paste, Some("Editor")),
        KeyBinding::new("f12", GoToDefinition, Some("Editor")),
        KeyBinding::new("shift-f12", FindReferences, Some("Editor")),
        KeyBinding::new("f1", Describe, Some("Editor")),
        KeyBinding::new("alt-left", GoBack, Some("Editor")),
        KeyBinding::new("alt-up", MoveLineUp, Some("Editor")),
        KeyBinding::new("alt-down", MoveLineDown, Some("Editor")),
        KeyBinding::new("shift-alt-down", CopyLineDown, Some("Editor")),
        KeyBinding::new("ctrl-shift-k", DeleteLine, Some("Editor")),
        KeyBinding::new("ctrl-alt-up", CursorAbove, Some("Editor")),
        KeyBinding::new("ctrl-alt-down", CursorBelow, Some("Editor")),
        KeyBinding::new("ctrl-d", SelectNext, Some("Editor")),
        KeyBinding::new("escape", OneCursor, Some("Editor")),
        KeyBinding::new("ctrl-tab", NextTab, Some("Editor")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("Editor")),
        KeyBinding::new("ctrl-pagedown", NextTab, Some("Editor")),
        KeyBinding::new("ctrl-pageup", PrevTab, Some("Editor")),
        KeyBinding::new("ctrl-w", CloseTab, Some("Editor")),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some("Editor")),
        KeyBinding::new("ctrl-z", Undo, Some("Editor")),
        KeyBinding::new("ctrl-y", Redo, Some("Editor")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("Editor")),
        KeyBinding::new("ctrl-s", Save, Some("Editor")),
        KeyBinding::new("ctrl-o", Open, Some("Editor")),
        KeyBinding::new("ctrl-shift-\\", GoToBracket, Some("Editor")),
        KeyBinding::new("ctrl-alt-n", NewFile, Some("Editor")),
        KeyBinding::new("f2", RenameFile, Some("Editor")),
        KeyBinding::new("ctrl-k", InlineEdit, Some("Editor")),
        KeyBinding::new("ctrl-alt-space", RequestCompletion, Some("Editor")),
        KeyBinding::new("ctrl-space", ShowCompletions, Some("Editor")),
        KeyBinding::new("ctrl-right", AcceptWord, Some("Editor")),
        KeyBinding::new("ctrl-left", WordLeft, Some("Editor")),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some("Editor")),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some("Editor")),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, Some("Editor")),
        KeyBinding::new("ctrl-delete", DeleteWordRight, Some("Editor")),
        // In the code Ctrl+/ comments lines, as other editors do; anywhere else (the box that
        // asks the agent, the panels) it still opens the model sheet, and Ctrl+Alt+/ opens it
        // from the code too.
        KeyBinding::new("ctrl-/", ToggleComment, Some("Editor")),
        KeyBinding::new("ctrl-shift-[", Fold, Some("Editor")),
        KeyBinding::new("ctrl-shift-]", Unfold, Some("Editor")),
        KeyBinding::new("ctrl-\\", SplitEditor, Some("Editor")),
        KeyBinding::new("ctrl-1", FocusLeftPane, Some("Editor")),
        KeyBinding::new("ctrl-2", FocusRightPane, Some("Editor")),
        KeyBinding::new("ctrl-down", AcceptLine, Some("Editor")),
        KeyBinding::new("alt-\\", SuggestLonger, Some("Editor")),
        KeyBinding::new("ctrl-alt-h", FileHistory, Some("Editor")),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-p", QuickOpen, None),
        KeyBinding::new("ctrl-f", FindText, None),
        KeyBinding::new("ctrl-shift-f", FindFolder, None),
        KeyBinding::new("ctrl-h", ReplaceText, None),
        KeyBinding::new("alt-c", ToggleCase, Some("Finder")),
        KeyBinding::new("alt-w", ToggleWord, Some("Finder")),
        KeyBinding::new("alt-r", ToggleRegex, Some("Finder")),
        KeyBinding::new("tab", Tab, Some("Finder")),
        KeyBinding::new("f3", FindNext, Some("Editor")),
        KeyBinding::new("shift-f3", FindPrevious, Some("Editor")),
        KeyBinding::new("ctrl-l", FocusAgent, None),
        KeyBinding::new("ctrl-/", ToggleModelPicker, None),
        KeyBinding::new("ctrl-alt-/", ToggleModelPicker, None),
        KeyBinding::new("ctrl-shift-p", CommandPalette, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-shift-l", ToggleBoard, None),
        KeyBinding::new("alt-f5", NextChange, Some("Editor")),
        KeyBinding::new("shift-alt-f5", PrevChange, Some("Editor")),
        KeyBinding::new("alt-f5", NextChange, Some("ReviewTab")),
        KeyBinding::new("shift-alt-f5", PrevChange, Some("ReviewTab")),
        KeyBinding::new("ctrl-w", CloseTab, Some("ReviewTab")),
        KeyBinding::new("ctrl-tab", NextTab, Some("ReviewTab")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("ReviewTab")),
        KeyBinding::new("ctrl-pagedown", NextTab, Some("ReviewTab")),
        KeyBinding::new("ctrl-pageup", PrevTab, Some("ReviewTab")),
        KeyBinding::new("up", Up, Some("ReviewTab")),
        KeyBinding::new("down", Down, Some("ReviewTab")),
        KeyBinding::new("pageup", PageUp, Some("ReviewTab")),
        KeyBinding::new("pagedown", PageDown, Some("ReviewTab")),
        KeyBinding::new("escape", OneCursor, Some("ReviewTab")),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("up", Up, Some("Finder")),
        KeyBinding::new("down", Down, Some("Finder")),
        KeyBinding::new("enter", Enter, Some("Finder")),
        KeyBinding::new("escape", OneCursor, Some("Finder")),
        KeyBinding::new("backspace", Backspace, Some("Finder")),
        KeyBinding::new("delete", Delete, Some("Finder")),
        KeyBinding::new("left", Left, Some("Finder")),
        KeyBinding::new("right", Right, Some("Finder")),
        KeyBinding::new("ctrl-a", SelectAll, Some("Finder")),
        KeyBinding::new("ctrl-v", Paste, Some("Finder")),
    ]
}

fn main() {
    if cli::dispatch() { return; }
    // The language first, so even a workspace that fails to open says why in it.
    if let Some(data) = cli::data_dir() { theme::load(&data); crash::install(data); }
    START.set(Instant::now()).ok();
    let file = std::env::args_os().nth(1).map(PathBuf::from);
    Application::new().with_assets(ui::Assets).run(move |cx: &mut App| {
        // Without the fonts the screens fall back to the system's; nothing else depends on them.
        let _ = cx.text_system().add_fonts(ui::fonts());
        cx.bind_keys(key_bindings());
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
        let options = WindowOptions {
            window_min_size: Some(size(px(1000.),px(600.))),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The app draws its own title row (as the old shell did), so the system one is left out.
            titlebar: Some(TitlebarOptions { title: Some("Pado".into()), appears_transparent: true, ..Default::default() }),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |_, cx| {
                cx.new(|cx| {
                    let mut editor = Editor::new(cx);
                    // A folder shows its tree; a file shows the tree of the project it is in.
                    match file.clone() {
                        Some(folder) if folder.is_dir() => editor.tree = Some(Tree::new(&folder)),
                        Some(path) => {
                            editor.tree = Some(Tree::new(&project_root(&path)));
                            editor.load(path, cx);
                        }
                        None => {}
                    }
                    match workspace::Workspace::new(editor.tree.as_ref().map(|t| t.root().to_path_buf())) { Ok(w) => {theme::load(&w.host.data);editor.workspace = Some(w);editor.restore_layout(cx)}, Err(e) => editor.note = e.into() }
                    editor
                })
            })
            .unwrap();
        window
            .update(cx, |editor, window, cx| {
                let view = cx.entity().downgrade();
                window.on_window_should_close(cx, move |_, cx| view.update(cx, |editor, cx| editor.can_close(cx)).unwrap_or(true));
                // A theme that follows Windows's app mode looks again when the window comes to the
                // front or the system's look changes.
                cx.observe_window_activation(window, |_, _, cx| if theme::refresh_system() { cx.notify() }).detach();
                cx.observe_window_appearance(window, |_, _, cx| if theme::refresh_system() { cx.notify() }).detach();
                if let Some(data) = cli::data_dir() { crash::tell(&data, window, cx); }
                window.focus(&editor.focus);
                cx.activate(true);
                if let Ok(steps) = std::env::var("PADO_TEST_STEPS") {
                    editor.run_steps(&steps, window, cx);
                }
            })
            .unwrap();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Action;

    /// A line of megabytes is drawn only as far as a screen could show; a short one whole.
    #[core::prelude::v1::test]
    fn a_long_line_is_drawn_only_as_far_as_a_screen_shows() {
        let text = Rope::from_str(&format!("\tshort\r\n{}\n", "가".repeat(DRAWN_CHARS * 10)));
        assert_eq!(drawn_line(&text, 0), " short");
        assert_eq!(drawn_line(&text, 1), "가".repeat(DRAWN_CHARS));
    }

    #[core::prelude::v1::test]
    fn every_key_the_first_run_guide_shows_is_bound() {
        let bound: Vec<String> = key_bindings().iter().map(|b| commands::shown_keys(b.keystrokes())).collect();
        for (what, keys) in workspace::onboarding::KEYS {
            assert!(bound.contains(&keys.join("+")), "{what}: {} is shown but not bound", keys.join("+"));
        }
        // The board's keys open the board, wherever the focus is.
        let board = key_bindings().into_iter().find(|b| commands::shown_keys(b.keystrokes()) == "Ctrl+Shift+L").unwrap();
        assert_eq!(board.action().name(), ToggleBoard.name());
        assert!(board.predicate().is_none());
    }
}
