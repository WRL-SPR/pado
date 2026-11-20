//! The list of what could go at the cursor, and the help with the arguments of the call being
//! typed (ROADMAP.md, "편집기 기본기"). The language server's items (`pado_lsp`) and the
//! snippets (`snippets`) are in one list; what is typed after the list opened narrows it, best
//! match first. The server answers when it answers: each question has its id, and an answer to
//! any but the last one asked is dropped. Typing is never held up for it.
//!
//! The list is drawn by `native_ui::completion`; this is what it shows and what taking an item does.
use crate::{Editor, snippets, theme};
use gpui::Context;
use pado_editor::snippet::{self, Layout, Snippet, TabAction, Vars};
use pado_editor::{Sel, cursors};
use pado_lsp::{CompletionItem, Event, SignatureHelp, TextEdit, Trigger};
use ropey::Rope;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Whether the list opens on its own while typing; on unless set off. Ctrl+Space opens it either way.
pub const AUTO_KEY: &str = "pado.editor.completion.auto";
/// How long typing must pause before the list is asked for, in milliseconds.
pub const DELAY_KEY: &str = "pado.editor.completion.delayMs";
pub const DEFAULT_DELAY: u64 = 100;
/// The delays the settings offer.
pub const DELAYS: [u64; 4] = [0, 100, 250, 500];
/// An answer slower than this shows that one is coming.
pub const LOADING_AFTER: Duration = Duration::from_millis(300);
/// How many rows the list shows at once.
pub const ROWS: usize = 10;
/// The protocol's kind for a snippet.
pub const SNIPPET: u8 = 15;

/// The list's settings, read again every few seconds rather than at every key.
#[derive(Clone, Copy, Debug)]
pub struct Prefs {
    pub auto: bool,
    pub delay: Duration,
}

pub fn prefs(data: &Path) -> Prefs {
    let auto = theme::setting(data, AUTO_KEY).and_then(|v| v.as_bool()).unwrap_or(true);
    let delay = theme::setting(data, DELAY_KEY).and_then(|v| v.as_u64()).unwrap_or(DEFAULT_DELAY).min(2000);
    Prefs { auto, delay: Duration::from_millis(delay) }
}

/// A short mark for an item's kind, and the palette's word for its colour.
pub fn kind_mark(kind: u8) -> (&'static str, Tint) {
    match kind {
        2 | 3 | 4 => ("ƒ", Tint::Function),
        5 | 10 => ("▪", Tint::Field),
        6 | 21 => ("𝑥", Tint::Variable),
        7 | 22 | 25 => ("C", Tint::Type),
        8 => ("I", Tint::Type),
        9 => ("{}", Tint::Plain),
        13 | 20 => ("E", Tint::Type),
        14 => ("k", Tint::Keyword),
        SNIPPET => ("✂", Tint::Snippet),
        17 | 19 => ("▤", Tint::Plain),
        _ => ("·", Tint::Plain),
    }
}

/// The colours the marks come in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Function,
    Field,
    Variable,
    Type,
    Keyword,
    Snippet,
    Plain,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the word that ends at `at` starts.
pub fn word_start(text: &Rope, at: usize) -> usize {
    let mut start = at.min(text.len_chars());
    while start > 0 && is_word(text.char(start - 1)) {
        start -= 1;
    }
    start
}

/// How well `candidate` matches what was typed, case ignored; None when it doesn't. A start
/// that matches beats letters found further in, and those found at the starts of the
/// candidate's words (`gV` in `getValue`, `ls` in `list_sort`) beat ones found anywhere.
pub fn score(candidate: &str, typed: &str) -> Option<u32> {
    if typed.is_empty() {
        return Some(0);
    }
    let cand: Vec<char> = candidate.chars().collect();
    let want: Vec<char> = typed.chars().collect();
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    if cand.len() >= want.len() && cand.iter().zip(&want).all(|(a, b)| lower(*a) == lower(*b)) {
        let same_case = cand.iter().zip(&want).filter(|(a, b)| a == b).count() as u32;
        return Some(10_000 + same_case * 10 - (cand.len() - want.len()).min(99) as u32);
    }
    // In order: a run goes on where it can, else a word's start, else any letter. The first
    // letter must start a word: `ue` does not find `value`.
    let starts_word = |i: usize| i == 0 || !is_word(cand[i - 1]) || (cand[i].is_uppercase() && cand[i - 1].is_lowercase()) || (is_word(cand[i]) && cand[i - 1] == '_');
    let (mut at, mut points, mut prev) = (0usize, 0u32, None::<usize>);
    for (k, w) in want.iter().enumerate() {
        let same = |i: usize| lower(cand[i]) == lower(*w);
        let i = if k > 0 && at < cand.len() && same(at) {
            at
        } else if let Some(i) = (at..cand.len()).find(|&i| same(i) && starts_word(i)) {
            i
        } else if k == 0 {
            return None;
        } else {
            (at..cand.len()).find(|&i| same(i))?
        };
        points += if starts_word(i) { 30 } else if prev.is_some_and(|p| p + 1 == i) { 15 } else { 1 };
        prev = Some(i);
        at = i + 1;
    }
    Some(points.saturating_sub((cand.len() / 8) as u32).max(1))
}

/// Where an item came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Server,
    Snippet,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub item: CompletionItem,
    pub source: Source,
    /// The server was asked for the rest of it, and answered.
    pub resolved: bool,
}

/// A snippet as an item of the list: its prefix is what is matched and its name the detail.
pub fn snippet_entries(snippets: &[Snippet]) -> Vec<Entry> {
    snippets
        .iter()
        .flat_map(|s| s.prefixes.iter().map(move |p| (s, p)))
        .map(|(s, prefix)| Entry {
            item: CompletionItem {
                label: prefix.clone(),
                kind: SNIPPET,
                detail: s.name.clone(),
                doc: if s.description.is_empty() { format!("```\n{}\n```", s.body) } else { format!("{}\n\n```\n{}\n```", s.description, s.body) },
                filter: prefix.clone(),
                // After the server's items that match as well.
                sort: format!("~{prefix}"),
                insert: s.body.clone(),
                snippet: true,
                edit: None,
                more: vec![],
                preselect: false,
                raw: serde_json::Value::Null,
            },
            source: Source::Snippet,
            resolved: true,
        })
        .collect()
}

/// The list at the cursor.
#[derive(Debug)]
pub struct List {
    pub path: Option<PathBuf>,
    /// Where the word being completed starts, in chars; from here to the cursor is what narrows it.
    pub start: usize,
    /// Where the cursor was when the server was last asked.
    pub asked_at: usize,
    pub entries: Vec<Entry>,
    /// The entries that match what is typed, best first.
    pub shown: Vec<usize>,
    /// Which of `shown` is chosen, and the first one on screen.
    pub selected: usize,
    pub top: usize,
    pub typed: String,
    /// The server's list was incomplete: typing on asks again.
    pub incomplete: bool,
    /// The question out to the server, and when it went; only its answer is taken.
    pub pending: Option<(u64, Instant)>,
    /// The entry being resolved, by the question's id.
    pub resolving: Option<(u64, usize)>,
}

impl List {
    pub fn new(path: Option<PathBuf>, start: usize, cursor: usize, snippets: Vec<Entry>) -> List {
        List { path, start, asked_at: cursor, entries: snippets, shown: vec![], selected: 0, top: 0, typed: String::new(), incomplete: false, pending: None, resolving: None }
    }

    /// Something is on screen to choose from.
    pub fn open(&self) -> bool {
        !self.shown.is_empty()
    }

    /// Nothing to show yet, and the answer is slow enough to say it is coming.
    pub fn loading(&self, now: Instant) -> bool {
        self.shown.is_empty() && self.pending.is_some_and(|(_, at)| now.duration_since(at) >= LOADING_AFTER)
    }

    pub fn chosen(&self) -> Option<&Entry> {
        self.shown.get(self.selected).map(|i| &self.entries[*i])
    }

    /// The server's answer to question `id`; false (and nothing changes) when it answers one
    /// asked before the last.
    pub fn take(&mut self, id: u64, incomplete: bool, items: Vec<CompletionItem>) -> bool {
        if self.pending.is_none_or(|(asked, _)| asked != id) {
            return false;
        }
        self.pending = None;
        self.incomplete = incomplete;
        self.entries.retain(|e| e.source != Source::Server);
        self.entries.extend(items.into_iter().map(|item| Entry { item, source: Source::Server, resolved: false }));
        self.resolving = None;
        let typed = std::mem::take(&mut self.typed);
        self.narrow(&typed, true);
        true
    }

    /// The list for what is typed now. The chosen item stays chosen when it still matches.
    pub fn narrow(&mut self, typed: &str, fresh: bool) {
        let keep = (!fresh).then(|| self.shown.get(self.selected).copied()).flatten();
        self.typed = typed.to_string();
        let mut scored: Vec<(u32, usize)> = self
            .entries
            .iter()
            .enumerate()
            // A snippet shows once something of its prefix is typed; the server's items at once.
            .filter(|(_, e)| e.source == Source::Server || !typed.is_empty())
            .filter_map(|(i, e)| Some((score(&e.item.filter, typed)?, i)))
            .collect();
        let entries = &self.entries;
        scored.sort_by(|(sa, a), (sb, b)| {
            let (ea, eb) = (&entries[*a].item, &entries[*b].item);
            sb.cmp(sa).then(eb.preselect.cmp(&ea.preselect)).then_with(|| ea.sort.cmp(&eb.sort)).then_with(|| ea.label.cmp(&eb.label))
        });
        self.shown = scored.into_iter().map(|(_, i)| i).collect();
        self.selected = keep.and_then(|k| self.shown.iter().position(|i| *i == k)).unwrap_or(0);
        self.top = self.top.min(self.selected);
        self.reveal();
    }

    /// Moves the choice by `by` rows, wrapping at the ends for one step and stopping for a page.
    pub fn step(&mut self, by: isize) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        self.selected = if by.abs() == 1 { (self.selected as isize + by).rem_euclid(n as isize) as usize } else { (self.selected as isize + by).clamp(0, n as isize - 1) as usize };
        self.reveal();
    }

    fn reveal(&mut self) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + ROWS {
            self.top = self.selected + 1 - ROWS;
        }
    }
}

/// The help with a call's arguments, while the cursor is in it.
#[derive(Debug)]
pub struct Help {
    pub help: SignatureHelp,
    /// The line it was asked on; the help goes when the cursor leaves it.
    pub line: usize,
}

/// Everything about the list and the help that the editor keeps.
#[derive(Debug, Default)]
pub struct State {
    pub list: Option<List>,
    pub help: Option<Help>,
    /// The question about arguments out to the server.
    pub help_pending: Option<u64>,
    /// Bumped at each key: a wait for typing to pause that sees another number has been overtaken.
    pub due: u64,
    /// The server is being looked at often while it is answering.
    pub polling: bool,
    /// An item taken before the server filled in its other edits: they are made when it does.
    pub after: Option<(u64, Option<PathBuf>)>,
    prefs: Option<(Instant, Prefs)>,
}

impl State {
    /// The list is on screen with something to choose.
    pub fn shown(&self) -> bool {
        self.list.as_ref().is_some_and(List::open)
    }

    /// Waiting on the server for something.
    pub fn waiting(&self) -> bool {
        self.list.as_ref().is_some_and(|l| l.pending.is_some()) || self.help_pending.is_some() || self.after.is_some()
    }

    pub fn close(&mut self) {
        self.list = None;
        self.due += 1;
    }
}

/// An edit's place as chars in the text as it is now. The server counted against the text when
/// it was asked; what was typed since went in at the cursor, so places at or after where it was
/// asked move with it.
fn char_of(text: &Rope, line: u32, col: u32, asked_at: usize, cursor: usize) -> usize {
    let line = (line as usize).min(text.len_lines().saturating_sub(1));
    let start = text.line_to_char(line);
    let row: String = text.slice(start..start + cursors::line_len(text, line)).to_string();
    let at = start + pado_lsp::char_col(&row, col);
    if at >= asked_at { (at as isize + cursor as isize - asked_at as isize).max(asked_at.min(cursor) as isize) as usize } else { at }
}

/// What taking an item does to the text: its other edits (`more`), and its own text put in
/// place of `main`, both counted in the text before any of it is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub more: Vec<(Range<usize>, String)>,
    pub main: Range<usize>,
    pub text: String,
    pub snippet: bool,
}

impl Plan {
    /// Where `main` is once the other edits are made.
    pub fn main_after_more(&self) -> Range<usize> {
        let shift: isize = self.more.iter().filter(|(r, _)| r.end <= self.main.start).map(|(r, t)| t.chars().count() as isize - r.len() as isize).sum();
        let at = |o: usize| (o as isize + shift).max(0) as usize;
        at(self.main.start)..at(self.main.end)
    }
}

pub fn plan(item: &CompletionItem, text: &Rope, start: usize, asked_at: usize, cursor: usize) -> Plan {
    let place = |e: &TextEdit| {
        let from = char_of(text, e.line, e.col, asked_at, cursor);
        from..char_of(text, e.end_line, e.end_col, asked_at, cursor).max(from)
    };
    let main = match &item.edit {
        // The server's range reaches to where the cursor was; it reaches to where it is now.
        Some(e) => {
            let r = place(e);
            r.start.min(cursor)..r.end.max(cursor)
        }
        None => start..cursor,
    };
    // Edits that would cross the item's own place are left out rather than made half.
    let more = item.more.iter().map(|e| (place(e), e.text.clone())).filter(|(r, _)| r.end <= main.start || r.start >= main.end).collect();
    Plan { more, main, text: item.insert.clone(), snippet: item.snippet }
}

/// What Tab does, first to last: take the list's choice, then `snippet::tab_action`'s order
/// (the AI suggestion, the snippet's next place, a snippet's prefix, indentation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKey {
    List,
    Then(TabAction),
}

pub fn tab_key(list: bool, suggestion: bool, in_snippet: bool, prefix_before: bool) -> TabKey {
    if list { TabKey::List } else { TabKey::Then(snippet::tab_action(suggestion, in_snippet, prefix_before)) }
}

/// What Enter does: take the list's choice when it is up, else a new line.
pub fn enter_takes_list(list: bool) -> bool {
    list
}

/// What Esc closes first: the list, then the help, then whatever Esc closed before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscKey {
    List,
    Help,
    Rest,
}

pub fn esc_key(list: bool, help: bool) -> EscKey {
    if list {
        EscKey::List
    } else if help {
        EscKey::Help
    } else {
        EscKey::Rest
    }
}

/// The AI's faint suggestion is drawn only when the list is not up: the two would sit on each other.
pub fn ghost_shown(list: bool) -> bool {
    !list
}

impl Editor {
    fn completion_prefs(&mut self) -> Prefs {
        if let Some((_, p)) = self.completion.prefs.filter(|(at, _)| at.elapsed() < Duration::from_secs(3)) {
            return p;
        }
        let data = self.workspace.as_ref().map(|w| w.host.data.clone()).or_else(crate::cli::data_dir);
        let p = data.as_deref().map(prefs).unwrap_or(Prefs { auto: true, delay: Duration::from_millis(DEFAULT_DELAY) });
        self.completion.prefs = Some((Instant::now(), p));
        p
    }

    /// Settings changed: read them again at the next key.
    pub(crate) fn completion_prefs_changed(&mut self) {
        self.completion.prefs = None;
    }

    /// The list is up with something to take.
    pub(crate) fn completion_shown(&self) -> bool {
        self.completion.shown()
    }

    fn completion_snippets(&self) -> Vec<Entry> {
        let Some(data) = self.workspace.as_ref().map(|w| w.host.data.clone()).or_else(crate::cli::data_dir) else { return vec![] };
        if !snippets::enabled(&data) {
            return vec![];
        }
        snippet_entries(&snippets::load(&data, self.path.as_deref().map_or("plaintext", snippets::language)))
    }

    /// Text was typed at the cursor (`new`): the list narrows or is asked again, opens after a
    /// pause, or closes; `(` and `,` ask for the help with the call's arguments, `)` closes it.
    pub(crate) fn completion_typed(&mut self, new: &str, cx: &mut Context<Self>) {
        if !self.more.is_empty() || self.anchor != self.head || self.ai_prompt.is_some() || self.path.is_none() {
            self.completion.close();
            return;
        }
        let Some(last) = new.chars().last() else { return };
        let (triggers, help_triggers, help_again) = match &self.server {
            Some((_, client)) => {
                let a = client.abilities();
                (a.completion_triggers.clone(), if a.signature { a.signature_triggers.clone() } else { vec![] }, a.signature_retriggers.clone())
            }
            None => (vec![], vec![], vec![]),
        };
        // Which of the server's characters the text before the cursor ends with.
        let tail = self.text().slice(self.head.saturating_sub(4)..self.head).to_string();
        let ends = |list: &[String]| list.iter().find(|t| !t.is_empty() && tail.ends_with(t.as_str())).cloned();
        let (trigger, help_trigger, help_again) = (ends(&triggers), ends(&help_triggers), ends(&help_again));
        // The help: a closing bracket ends it; the server's characters ask for it.
        if last == ')' {
            self.completion.help = None;
            self.completion.help_pending = None;
        } else if let Some(t) = help_trigger.or(help_again.filter(|_| self.completion.help.is_some())) {
            self.signature_ask(Some(t), cx);
        }
        let several = new.chars().count() > 1;
        let head = self.head;
        if let Some(list) = self.completion.list.as_mut() {
            if trigger.is_none() && !several && is_word(last) && list.start <= head && self.buffer.text().slice(list.start..head).chars().all(is_word) {
                // Narrowed now; asked again when the server said its list was not all of it.
                let typed = self.buffer.text().slice(list.start..head).to_string();
                list.narrow(&typed, false);
                if list.incomplete {
                    self.completion_ask(Trigger::Incomplete, cx);
                }
                return cx.notify();
            }
            self.completion.close();
        }
        if several || !(is_word(last) || trigger.is_some()) {
            return;
        }
        let prefs = self.completion_prefs();
        if !prefs.auto {
            return;
        }
        let why = trigger.map(Trigger::Char).unwrap_or(Trigger::Invoked);
        self.completion.due += 1;
        let (due, at) = (self.completion.due, self.head);
        if prefs.delay.is_zero() {
            return self.completion_ask(why, cx);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(prefs.delay).await;
            let _ = this.update(cx, |ed, cx| {
                if ed.completion.due == due && ed.head == at && ed.completion.list.is_none() {
                    ed.completion_ask(why, cx);
                }
            });
        })
        .detach();
    }

    /// Backspace and Delete: the list narrows to what is left, or closes when the word is gone.
    pub(crate) fn completion_deleted(&mut self, cx: &mut Context<Self>) {
        let head = self.head;
        let Some(list) = self.completion.list.as_mut() else { return };
        if head < list.start || head == list.start && list.typed.is_empty() || !self.more.is_empty() {
            return self.completion.close();
        }
        let typed = self.buffer.text().slice(list.start..head).to_string();
        list.narrow(&typed, false);
        cx.notify();
    }

    /// Ctrl+Space: the list for the cursor, now, whatever the settings say.
    pub(crate) fn completion_invoke(&mut self, cx: &mut Context<Self>) {
        if !self.more.is_empty() || self.ai_prompt.is_some() || self.path.is_none() {
            return;
        }
        self.completion.close();
        self.completion_ask(Trigger::Invoked, cx);
        if self.completion.list.as_ref().is_some_and(|l| l.entries.is_empty() && l.pending.is_none()) {
            self.completion.close();
            self.note = crate::i18n::t("editor.completion.none").into();
        }
    }

    /// Asks the server what could go at the cursor; the snippets are there at once.
    pub(crate) fn completion_ask(&mut self, why: Trigger, cx: &mut Context<Self>) {
        let head = self.head;
        let start = word_start(self.text(), head);
        let (line, col) = self.cursor_for_server();
        let keep = self.completion.list.take().filter(|l| l.start == start && l.path == self.path);
        let mut list = keep.unwrap_or_else(|| List::new(self.path.clone(), start, head, self.completion_snippets()));
        list.asked_at = head;
        if let (Some((_, client)), Some(path)) = (&mut self.server, self.path.clone()) {
            if client.abilities().completion {
                if self.unsent {
                    client.change(&path, &self.buffer.text().to_string());
                    self.unsent = false;
                }
                list.pending = Some((client.completion(&path, line, col, &why), Instant::now()));
            }
        }
        let typed = self.buffer.text().slice(start..head).to_string();
        list.narrow(&typed, false);
        if list.entries.is_empty() && list.pending.is_none() {
            self.completion.list = None;
            return;
        }
        self.completion.list = Some(list);
        self.completion_poll(cx);
        cx.notify();
    }

    fn signature_ask(&mut self, typed: Option<String>, cx: &mut Context<Self>) {
        let (line, col) = self.cursor_for_server();
        let again = self.completion.help.is_some();
        let (Some((_, client)), Some(path)) = (&mut self.server, self.path.clone()) else { return };
        if self.unsent {
            client.change(&path, &self.buffer.text().to_string());
            self.unsent = false;
        }
        self.completion.help_pending = Some(client.signature_help(&path, line, col, typed.as_deref(), again));
        self.completion_poll(cx);
    }

    /// While the server is answering, it is looked at every few milliseconds rather than at the
    /// window's slower tick; the loop ends with the answer.
    fn completion_poll(&mut self, cx: &mut Context<Self>) {
        if self.completion.polling || !self.completion.waiting() {
            return;
        }
        self.completion.polling = true;
        cx.spawn(async move |this, cx| {
            let (mut loading, started) = (false, Instant::now());
            loop {
                cx.background_executor().timer(Duration::from_millis(15)).await;
                let go_on = this.update(cx, |ed, cx| {
                    ed.poll_server(cx);
                    let now = ed.completion.list.as_ref().is_some_and(|l| l.loading(Instant::now()));
                    if now != loading {
                        loading = now;
                        cx.notify();
                    }
                    // A server that never answers is left to the window's own tick.
                    let go_on = ed.completion.waiting() && ed.server.is_some() && started.elapsed() < Duration::from_secs(10);
                    if !go_on {
                        ed.completion.polling = false;
                    }
                    go_on
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// An answer from the server about the list or the help; one to an older question is dropped.
    pub(crate) fn completion_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Completion { id, incomplete, items } => {
                let Some(list) = self.completion.list.as_mut() else { return };
                if !list.take(id, incomplete, items) {
                    return;
                }
                if list.entries.is_empty() {
                    self.completion.list = None;
                }
                self.completion_resolve_chosen();
            }
            Event::Resolved { id, item } => {
                if let Some((_, path)) = self.completion.after.take_if(|(asked, _)| *asked == id) {
                    // Taken before its other edits were known: they are made now, in the same file.
                    if path == self.path && !item.more.is_empty() {
                        let head = self.head;
                        let plan = plan(&CompletionItem { edit: None, ..item }, self.buffer.text(), head, head, head);
                        if !plan.more.is_empty() {
                            let shift: isize = plan.more.iter().filter(|(r, _)| r.end <= head).map(|(r, t)| t.chars().count() as isize - r.len() as isize).sum();
                            let done = self.buffer.edit_many(&plan.more);
                            self.settle(done, 0, cx);
                            let at = (head as isize + shift).max(0) as usize;
                            self.set_sels(vec![Sel::caret(at)], at);
                        }
                    }
                    return cx.notify();
                }
                let Some(list) = self.completion.list.as_mut() else { return };
                let Some((_, index)) = list.resolving.take_if(|(asked, _)| *asked == id) else { return };
                if let Some(entry) = list.entries.get_mut(index) {
                    entry.resolved = true;
                    if !item.doc.is_empty() {
                        entry.item.doc = item.doc;
                    }
                    if !item.detail.is_empty() {
                        entry.item.detail = item.detail;
                    }
                    if !item.more.is_empty() {
                        entry.item.more = item.more;
                    }
                }
                self.completion_resolve_chosen();
            }
            Event::Signature { id, help } => {
                if self.completion.help_pending != Some(id) {
                    return;
                }
                self.completion.help_pending = None;
                let line = self.position(self.head).0;
                self.completion.help = help.map(|help| Help { help, line });
            }
            _ => return,
        }
        cx.notify();
    }

    /// Asks the server for the rest of the chosen item, once.
    fn completion_resolve_chosen(&mut self) {
        let Some((_, client)) = &mut self.server else { return };
        if !client.abilities().resolve {
            return;
        }
        let Some(list) = self.completion.list.as_mut() else { return };
        let Some(&index) = list.shown.get(list.selected) else { return };
        let entry = &list.entries[index];
        if entry.resolved || entry.source != Source::Server || list.resolving.is_some_and(|(_, i)| i == index) {
            return;
        }
        list.resolving = Some((client.resolve(&entry.item), index));
    }

    /// Up, Down, PgUp, PgDn while the list is up; false when it isn't.
    pub(crate) fn completion_step(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some(list) = self.completion.list.as_mut().filter(|l| l.open()) else { return false };
        list.step(by);
        self.completion_resolve_chosen();
        self.completion_poll(cx);
        cx.notify();
        true
    }

    /// Picks a row with the mouse and takes it.
    pub(crate) fn completion_pick(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(list) = self.completion.list.as_mut().filter(|l| row < l.shown.len()) {
            list.selected = row;
            self.completion_accept(cx);
        }
    }

    /// Enter or Tab while the list is up: the chosen item goes in. False when there was no list.
    pub(crate) fn completion_accept(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(list) = self.completion.list.take().filter(|l| l.open()) else { return false };
        self.completion.close();
        let Some(entry) = list.chosen().cloned() else { return false };
        let head = self.head;
        let mut plan = plan(&entry.item, self.buffer.text(), list.start.min(head), list.asked_at, head);
        if self.crlf {
            plan.text = plan.text.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        // Taken before the server said what else it does: asked now, made when it answers.
        let ask_rest = entry.source == Source::Server && !entry.resolved && entry.item.more.is_empty() && self.server.as_ref().is_some_and(|(_, c)| c.abilities().resolve);
        if plan.snippet {
            if !plan.more.is_empty() {
                self.buffer.break_undo_group();
                let done = self.buffer.edit_many(&plan.more);
                self.settle(done, 0, cx);
            }
            let range = plan.main_after_more();
            let text = self.buffer.text();
            let line = text.char_to_line(range.start.min(text.len_chars()));
            let start = text.line_to_char(line);
            let current_line = text.slice(start..start + cursors::line_len(text, line)).to_string();
            let indent: String = current_line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let unit = { let p = theme::editor_prefs(); if p.insert_spaces { " ".repeat(p.tab_size as usize) } else { "\t".to_string() } };
            let vars = Vars { path: self.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), selected: String::new(), line, current_line, current_word: String::new() };
            let body = plan.text.replace("\r\n", "\n");
            let expansion = snippet::expand(&body, Layout { indent: &indent, unit: &unit, eol: if self.crlf { "\r\n" } else { "\n" } }, &vars);
            self.snippet_lay_out(range, expansion, cx);
        } else {
            let range = plan.main_after_more();
            let end = range.start + plan.text.chars().count();
            let mut edits = plan.more.clone();
            edits.push((plan.main.clone(), plan.text.clone()));
            self.buffer.break_undo_group();
            let done = self.buffer.edit_many(&edits);
            self.buffer.break_undo_group();
            self.settle(done, 0, cx);
            self.set_sels(vec![Sel::caret(end)], end);
        }
        if ask_rest && let Some((_, client)) = &mut self.server {
            self.completion.after = Some((client.resolve(&entry.item), self.path.clone()));
            self.completion_poll(cx);
        }
        // Taken as chosen: the AI is not asked about this cursor straight away.
        self.ai_requested = self.ai_stamp();
        cx.notify();
        true
    }

    /// Esc: the list, then the help. True when one of them was closed.
    pub(crate) fn completion_escape(&mut self) -> bool {
        match esc_key(self.completion.list.is_some(), self.completion.help.is_some()) {
            EscKey::List => self.completion.close(),
            EscKey::Help => {
                self.completion.help = None;
                self.completion.help_pending = None;
            }
            EscKey::Rest => return false,
        }
        true
    }

    /// Before a frame: the list and the help go when the cursor left where they were for.
    pub(crate) fn completion_check(&mut self) {
        let head = self.head;
        let line = self.position(head).0;
        let single = self.more.is_empty() && self.anchor == head;
        if let Some(list) = &self.completion.list {
            let text = self.buffer.text();
            let fits = single && list.path == self.path && head >= list.start && head <= text.len_chars() && text.char_to_line(list.start.min(text.len_chars())) == line && text.slice(list.start..head).chars().all(is_word);
            if !fits {
                self.completion.close();
            }
        }
        if self.completion.help.as_ref().is_some_and(|h| h.line != line || !single) {
            self.completion.help = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pado_editor::Buffer;
    use pado_lsp::{Client, fake};
    use serde_json::{Value, json};

    fn wait_list(client: &mut Client, id: u64) -> (u64, bool, Vec<CompletionItem>) {
        client
            .wait(Duration::from_secs(5), |e| match e {
                Event::Completion { id: got, incomplete, items } if *got == id => Some((*got, *incomplete, items.clone())),
                _ => None,
            })
            .expect("an answer")
    }

    /// Applies a plan as the editor does for an item that is not a snippet.
    fn apply(buffer: &mut Buffer, plan: &Plan) -> usize {
        let end = plan.main_after_more().start + plan.text.chars().count();
        let mut edits = plan.more.clone();
        edits.push((plan.main.clone(), plan.text.clone()));
        buffer.edit_many(&edits);
        end
    }

    #[test]
    fn typing_narrows_the_list_best_match_first_case_ignored() {
        assert!(score("getValue", "gv").is_some() && score("getValue", "GETV").is_some());
        assert!(score("value", "ue").is_none(), "a letter inside a word does not start a match");
        assert!(score("len", "x").is_none());
        // A start that matches beats letters found further in; the same case beats another.
        assert!(score("print", "pr") > score("sprint_run", "pr"));
        assert!(score("Print", "Pr") > score("print", "Pr"));
        assert!(score("list_sort", "ls") > score("lists", "ls"));

        let item = |label: &str, sort: &str| CompletionItem { label: label.into(), kind: 2, detail: String::new(), doc: String::new(), filter: label.into(), sort: sort.into(), insert: label.into(), snippet: false, edit: None, more: vec![], preselect: false, raw: Value::Null };
        let mut list = List::new(None, 0, 0, snippet_entries(&[Snippet { name: "For loop".into(), prefixes: vec!["for".into()], body: "for ${1:x} in ${2:xs} {\n\t$0\n}".into(), description: String::new() }]));
        list.pending = Some((1, Instant::now()));
        assert!(list.take(1, false, vec![item("format", "2"), item("from", "1"), item("Iterator", "3"), item("for_each", "4")]));
        // Nothing typed: the server's own order, and no snippet yet.
        let labels = |l: &List| l.shown.iter().map(|i| l.entries[*i].item.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&list), ["from", "format", "Iterator", "for_each"]);
        list.narrow("FO", false);
        // The snippet is in the list now, ranked as the server's items are.
        // Letters found further in (`from`) come after every start that matches.
        assert_eq!(labels(&list), ["for", "format", "for_each", "from"]);
        assert_eq!(list.entries[list.shown[0]].source, Source::Snippet);
        assert_eq!(kind_mark(list.entries[list.shown[0]].item.kind).1, Tint::Snippet);
        // `from` was chosen and still matches: it stays chosen.
        assert_eq!(list.chosen().unwrap().item.label, "from");
        // The choice wraps at the ends one row at a time, and stops for a page.
        list.step(1);
        assert_eq!(list.selected, 0);
        list.step(-1);
        assert_eq!(list.selected, 3);
        list.step(-10);
        assert_eq!(list.selected, 0);
        list.step(2);
        // The chosen item stays chosen while it matches.
        list.narrow("for", false);
        assert_eq!(list.chosen().unwrap().item.label, "for_each");
        list.narrow("forx", false);
        assert!(!list.open());
    }

    #[test]
    fn an_answer_to_an_older_question_is_dropped() {
        let mut client = fake::client(fake::abilities(), |method, params| match method {
            // Each answer says which column it was for.
            "textDocument/completion" => json!([{ "label": format!("at{}", params["position"]["character"]) }]),
            _ => Value::Null,
        });
        let path = Path::new("C:/p/a.rs");
        client.open(path, "fn f() { x. }");
        let mut list = List::new(Some(path.into()), 11, 11, vec![]);
        let slow = client.completion(path, 0, 11, &Trigger::Char(".".into()));
        list.pending = Some((slow, Instant::now()));
        // Typed on before it answered: asked again.
        let fresh = client.completion(path, 0, 12, &Trigger::Invoked);
        list.pending = Some((fresh, Instant::now()));
        let (id, incomplete, items) = wait_list(&mut client, slow);
        assert!(!list.take(id, incomplete, items), "the old answer is not taken");
        assert!(list.entries.is_empty() && list.pending.is_some());
        let (id, incomplete, items) = wait_list(&mut client, fresh);
        assert!(list.take(id, incomplete, items));
        assert_eq!(list.chosen().unwrap().item.label, "at12");
        assert!(list.pending.is_none());
        // Slow to answer: it says so after a while, and only while nothing is shown.
        let mut empty = List::new(None, 0, 0, vec![]);
        empty.pending = Some((9, Instant::now() - LOADING_AFTER));
        assert!(empty.loading(Instant::now()));
        empty.pending = Some((9, Instant::now()));
        assert!(!empty.loading(Instant::now()));
    }

    /// An item with its own range and an import made with it, as rust-analyzer gives them; the
    /// cursor ends after the item, and what was typed since the question is replaced too.
    #[test]
    fn an_items_edit_and_its_other_edits_go_in_together() {
        let mut client = fake::client(fake::abilities(), |method, _| match method {
            "textDocument/completion" => json!({ "isIncomplete": false, "items": [{
                "label": "HashMap", "kind": 22,
                "textEdit": { "range": { "start": { "line": 1, "character": 12 }, "end": { "line": 1, "character": 14 } }, "newText": "HashMap" },
                "additionalTextEdits": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "use std::collections::HashMap;\n" }]
            }] }),
            _ => Value::Null,
        });
        let path = Path::new("C:/p/a.rs");
        let before = "fn main() {\n    let m = Ha\n}\n";
        client.open(path, before);
        let mut buffer = Buffer::from_text(before);
        let asked_at = "fn main() {\n    let m = Ha".chars().count();
        let id = client.completion(path, 1, 14, &Trigger::Invoked);
        let (_, _, items) = wait_list(&mut client, id);
        // `sh` typed while the server answered.
        buffer.edit_many(&[(asked_at..asked_at, "sh".into())]);
        let cursor = asked_at + 2;
        let start = word_start(buffer.text(), cursor);
        let plan = plan(&items[0], buffer.text(), start, asked_at, cursor);
        assert_eq!(plan.main, start..cursor);
        let end = apply(&mut buffer, &plan);
        assert_eq!(buffer.text().to_string(), "use std::collections::HashMap;\nfn main() {\n    let m = HashMap\n}\n");
        assert_eq!(end, "use std::collections::HashMap;\nfn main() {\n    let m = HashMap".chars().count());
    }

    /// A snippet item is laid out as P5's snippets are: its places to fill in, Tab going from one
    /// to the next.
    #[test]
    fn a_snippet_item_is_laid_out_with_its_places() {
        let mut client = fake::client(fake::abilities(), |method, _| match method {
            "textDocument/completion" => json!([{ "label": "push", "kind": 2, "insertTextFormat": 2, "insertText": "push(${1:value})$0" }]),
            _ => Value::Null,
        });
        let path = Path::new("C:/p/a.rs");
        let before = "fn f(v: &mut Vec<u8>) {\n    v.pu\n}\n";
        client.open(path, before);
        let mut buffer = Buffer::from_text(before);
        let cursor = "fn f(v: &mut Vec<u8>) {\n    v.pu".chars().count();
        let id = client.completion(path, 1, 8, &Trigger::Invoked);
        let (_, _, items) = wait_list(&mut client, id);
        let plan = plan(&items[0], buffer.text(), word_start(buffer.text(), cursor), cursor, cursor);
        assert!(plan.snippet);
        let expansion = snippet::expand(&plan.text, Layout { indent: "    ", unit: "    ", eol: "\n" }, &Vars::default());
        let range = plan.main_after_more();
        buffer.edit_many(&[(range.clone(), expansion.text.clone())]);
        assert_eq!(buffer.text().to_string(), "fn f(v: &mut Vec<u8>) {\n    v.push(value)\n}\n");
        let mut session = snippet::Session::start(&expansion, range.start, buffer.text());
        let first = session.sels();
        assert_eq!(buffer.text().slice(first[0].range()).to_string(), "value");
        // The value typed in, then Tab: past the closing bracket, and the snippet is done.
        let done = buffer.edit_many(&[(first[0].range(), "7".into())]);
        assert!(session.edited(&done.edits, buffer.text()));
        let end = session.next();
        assert!(session.done());
        assert_eq!(end[0].head, "fn f(v: &mut Vec<u8>) {\n    v.push(7)".chars().count());
        // And with the list closed Tab goes to the snippet's next place, not the list.
        assert_eq!(tab_key(false, false, true, false), TabKey::Then(TabAction::NextStop));
    }

    #[test]
    fn the_user_snippets_are_in_the_list_as_snippets() {
        let entries = snippet_entries(&[Snippet { name: "Print".into(), prefixes: vec!["pr".into(), "print".into()], body: "println!(\"{}\", ${1:x});".into(), description: "Prints".into() }]);
        assert_eq!(entries.len(), 2);
        let e = &entries[0];
        assert_eq!((e.item.kind, e.item.detail.as_str(), e.item.snippet, e.source), (SNIPPET, "Print", true, Source::Snippet));
        assert!(e.item.doc.starts_with("Prints"));
        let buffer = Buffer::from_text("    pr");
        let plan = plan(&e.item, buffer.text(), 4, 6, 6);
        assert_eq!(plan.main, 4..6);
    }

    #[test]
    fn signature_help_answers_are_taken_only_for_the_last_question() {
        let mut client = fake::client(fake::abilities(), |method, params| match method {
            "textDocument/signatureHelp" => json!({ "signatures": [{ "label": "add(a, b)", "parameters": [{ "label": "a" }, { "label": "b" }] }], "activeParameter": if params["context"]["triggerCharacter"] == "," { 1 } else { 0 } }),
            _ => Value::Null,
        });
        let path = Path::new("C:/p/a.py");
        client.open(path, "add(1, ");
        let first = client.signature_help(path, 0, 4, Some("("), false);
        let second = client.signature_help(path, 0, 7, Some(","), true);
        let mut taken = None;
        let mut pending = Some(second);
        for _ in 0..2 {
            let (id, help) = client.wait(Duration::from_secs(5), |e| match e {
                Event::Signature { id, help } => Some((*id, help.clone())),
                _ => None,
            }).unwrap();
            if pending == Some(id) {
                pending = None;
                taken = help;
            } else {
                assert_eq!(id, first);
            }
        }
        let help = taken.unwrap();
        let s = &help.signatures[help.active];
        assert_eq!((s.active, &s.label[s.params[1].clone()]), (Some(1), "b"));
    }

    /// A real server, put in place by Pado's own installer in a folder of its own: after `obj.`
    /// the list has the object's methods, and taking one writes it in. Fetches basedpyright
    /// from npm, so it runs only when asked: `cargo test -- --ignored a_real_server`.
    #[test]
    #[ignore]
    fn a_real_server_lists_an_objects_members_after_a_dot() {
        let base = std::env::temp_dir().join(format!("pado-p6-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let servers = base.join("servers");
        let python = pado_core::lspinstall::for_file("a.py").unwrap();
        crate::workspace::lsp_servers::install_into(&servers, python, false).expect("basedpyright is put in place");
        let launch = pado_lsp::launch_for("app.py", &servers).expect("the installed server is found");
        let dir = base.join("project");
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("app.py");
        let text = "class Greeter:\n    def hello(self, name: str) -> str:\n        \"\"\"Says hello.\"\"\"\n        return name\n\n\nobj = Greeter()\nobj.\n";
        std::fs::write(&app, text).unwrap();
        let mut client = Client::start(&launch, &dir, Duration::from_secs(60)).unwrap();
        assert!(client.abilities().completion && client.abilities().completion_triggers.iter().any(|t| t == "."), "{:?}", client.abilities());
        client.open(&app, text);
        let id = client.completion(&app, 7, 4, &Trigger::Char(".".into()));
        let (id, incomplete, items) = client
            .wait(Duration::from_secs(60), |e| match e {
                Event::Completion { id: got, incomplete, items } if *got == id => Some((*got, *incomplete, items.clone())),
                _ => None,
            })
            .expect("an answer after the dot");
        let buffer = Buffer::from_text(text);
        let at = text.find("obj.\n").unwrap() + 4;
        let mut list = List::new(Some(app.clone()), at, at, vec![]);
        list.pending = Some((id, Instant::now()));
        assert!(list.take(id, incomplete, items));
        list.narrow("he", false);
        let chosen = list.chosen().expect("something matches he").item.clone();
        assert_eq!(chosen.label, "hello");
        // Its documentation comes when it is asked for.
        if client.abilities().resolve {
            let id = client.resolve(&chosen);
            let doc = client.wait(Duration::from_secs(30), |e| match e {
                Event::Resolved { id: got, item } if *got == id => Some(item.doc.clone()),
                _ => None,
            });
            eprintln!("resolved documentation: {doc:?}");
        }
        let mut typed = buffer;
        typed.edit_many(&[(at..at, "he".into())]);
        let p = plan(&chosen, typed.text(), at, at, at + 2);
        apply(&mut typed, &p);
        assert!(typed.text().to_string().contains("\nobj.hello"), "{}", typed.text());
        // And `(` after it: the help names the argument being typed.
        let called = text.replace("obj.\n", "obj.hello(\n");
        client.change(&app, &called);
        let id = client.signature_help(&app, 7, 10, Some("("), false);
        let help = client.wait(Duration::from_secs(30), |e| match e {
            Event::Signature { id: got, help } if *got == id => Some(help.clone()),
            _ => None,
        });
        let help = help.flatten().expect("help with the arguments");
        let s = &help.signatures[help.active];
        let active = s.active.and_then(|a| s.params.get(a)).cloned().expect("an argument marked");
        assert_eq!(s.label.chars().skip(active.start).take(active.len()).collect::<String>(), "name: str", "{s:?}");
        drop(client);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn keys_go_to_the_list_first() {
        use TabAction::*;
        // Tab: the list, then the AI's suggestion, the snippet's next place, a prefix, indentation.
        assert_eq!(tab_key(true, true, true, true), TabKey::List);
        assert_eq!(tab_key(false, true, true, true), TabKey::Then(Accept));
        assert_eq!(tab_key(false, false, true, true), TabKey::Then(NextStop));
        assert_eq!(tab_key(false, false, false, true), TabKey::Then(Expand));
        assert_eq!(tab_key(false, false, false, false), TabKey::Then(Indent));
        // Enter takes the list's choice only while it is up.
        assert!(enter_takes_list(true) && !enter_takes_list(false));
        // Esc closes the list, then the help, then what it closed before.
        assert_eq!(esc_key(true, true), EscKey::List);
        assert_eq!(esc_key(false, true), EscKey::Help);
        assert_eq!(esc_key(false, false), EscKey::Rest);
        // The AI's faint text is not drawn under the list.
        assert!(!ghost_shown(true) && ghost_shown(false));
    }
}
