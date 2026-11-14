//! A terminal's screen. What a shell prints (text and the control sequences of an xterm-like
//! terminal) is fed in, and comes out as a grid of cells with colours, a cursor, and the lines
//! that scrolled off the top. Nothing here draws or runs anything: a shell reads the grid and
//! paints it, and writes back the answers the screen owes ([`Screen::take_replies`]).
//!
//! What is kept is bounded: the grid is at most [`MAX_COLS`] by [`MAX_ROWS`], and at most
//! [`SCROLLBACK`] lines that left the top are remembered, the oldest going first.
//!
//! It understands what shells and common command-line programs send (cursor movement, erasing,
//! colours, scrolling regions, the alternate screen, titles) and ignores the rest. It is not a
//! complete terminal: no mouse reporting, no sixel, no reflow when the width changes.
use std::collections::VecDeque;

/// How many lines that scrolled off the top are kept.
pub const SCROLLBACK: usize = 5_000;
pub const MAX_COLS: usize = 500;
pub const MAX_ROWS: usize = 200;
/// The longest window title and the longest run of an escape sequence's text kept.
const MAX_TEXT: usize = 2_000;
/// Answers waiting to be written back are few; a flood of questions is not answered twice over.
const MAX_REPLIES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Color {
    /// The terminal's own foreground or background.
    #[default]
    Default,
    /// One of the 256: 0–7 the plain eight, 8–15 the bright ones, then the cube and the greys.
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
    /// The second column of a character two columns wide; holds nothing of its own.
    pub tail: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', style: Style::default(), tail: false }
    }
}

pub type Line = Vec<Cell>;

/// Whether a character takes two columns: Hangul, CJK, full-width forms, most emoji.
pub fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xA960..=0xA97F | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD)
}

/// Whether a character adds to the one before it and takes no column: combining marks, joiners.
fn zero_width(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFEFF | 0xE0100..=0xE01EF)
}

#[derive(Clone, Copy, Default)]
struct Cursor {
    x: usize,
    y: usize,
    style: Style,
    /// The last column was written: the next character goes to the next line first.
    wrap: bool,
}

enum State {
    Ground,
    Escape,
    /// `ESC (` and the like: one more character names a character set, which is ignored.
    Charset,
    Csi,
    /// An operating-system command (a title), up to BEL or `ESC \`.
    Osc,
    /// A string this screen has no use for (DCS, APC, PM, SOS), up to `ESC \`.
    Ignore,
}

pub struct Screen {
    cols: usize,
    rows: usize,
    grid: Vec<Line>,
    scrollback: VecDeque<Line>,
    cursor: Cursor,
    saved: Cursor,
    /// The rows that scroll: first and last, inclusive.
    region: (usize, usize),
    /// The main screen and its cursor, while a full-screen program shows the alternate one.
    main: Option<(Vec<Line>, Cursor)>,
    state: State,
    params: Vec<u16>,
    /// A parameter is being read (so `ESC [ ; 5 H` has an empty first one).
    param_open: bool,
    private: Option<char>,
    intermediate: Option<char>,
    text: String,
    /// The character before `ESC` inside a string, to see `ESC \`.
    string_escape: bool,
    replies: Vec<String>,
    title: String,
    /// The cursor is shown.
    pub cursor_visible: bool,
    /// Arrow keys are to be sent as `ESC O A` rather than `ESC [ A`.
    pub application_cursor: bool,
    /// Pasted text is to be wrapped in `ESC [ 200 ~` and `ESC [ 201 ~`.
    pub bracketed_paste: bool,
    autowrap: bool,
    /// Counts every change, so a painter knows when to paint again.
    pub revision: u64,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let (cols, rows) = (cols.clamp(2, MAX_COLS), rows.clamp(1, MAX_ROWS));
        Screen {
            cols,
            rows,
            grid: vec![vec![Cell::default(); cols]; rows],
            scrollback: VecDeque::new(),
            cursor: Cursor::default(),
            saved: Cursor::default(),
            region: (0, rows - 1),
            main: None,
            state: State::Ground,
            params: vec![],
            param_open: false,
            private: None,
            intermediate: None,
            text: String::new(),
            string_escape: false,
            replies: vec![],
            title: String::new(),
            cursor_visible: true,
            application_cursor: false,
            bracketed_paste: false,
            autowrap: true,
            revision: 0,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }
    /// The cursor's column and row on the grid.
    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor.x.min(self.cols - 1), self.cursor.y)
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    /// A full-screen program (an editor, a pager) has the screen.
    pub fn alternate(&self) -> bool {
        self.main.is_some()
    }
    /// How many lines have scrolled off the top and are still kept.
    pub fn history(&self) -> usize {
        self.scrollback.len()
    }
    /// A line by its distance above the grid's bottom row: 0 is the bottom row, `rows - 1` the
    /// top one, and beyond that the lines that scrolled off, newest first.
    pub fn line(&self, above_bottom: usize) -> Option<&Line> {
        if above_bottom < self.rows {
            self.grid.get(self.rows - 1 - above_bottom)
        } else {
            let back = above_bottom - self.rows;
            self.scrollback.len().checked_sub(back + 1).and_then(|i| self.scrollback.get(i))
        }
    }
    /// What the terminal owes the program in answer (where the cursor is, what it is), to be
    /// written to the shell.
    pub fn take_replies(&mut self) -> Vec<String> {
        std::mem::take(&mut self.replies)
    }
    /// The grid as text, a line per row, without trailing blanks. For tests and for copying.
    pub fn text(&self) -> String {
        self.grid.iter().map(|line| line_text(line)).collect::<Vec<_>>().join("\n")
    }

    /// Gives the grid a new size. Lines are cut or padded, not re-wrapped; rows that no longer
    /// fit above the cursor go to the lines kept. A shell repaints its prompt after this.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.clamp(2, MAX_COLS), rows.clamp(1, MAX_ROWS));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        let fit = |grid: &mut Vec<Line>| {
            for line in grid.iter_mut() {
                line.resize(cols, Cell::default());
                // Half of a wide character can't stand alone at the new edge.
                if line.last().is_some_and(|c| wide(c.ch) && !c.tail) {
                    *line.last_mut().unwrap() = Cell::default();
                }
            }
        };
        // Rows leave from the top while the cursor would otherwise fall off the bottom.
        while self.grid.len() > rows {
            if self.cursor.y + 1 < self.grid.len() && self.grid.last().is_some_and(|l| l.iter().all(|c| *c == Cell::default())) {
                self.grid.pop();
            } else {
                let line = self.grid.remove(0);
                if self.main.is_none() {
                    self.keep(line);
                }
                self.cursor.y = self.cursor.y.saturating_sub(1);
            }
        }
        while self.grid.len() < rows {
            self.grid.push(vec![Cell::default(); cols]);
        }
        fit(&mut self.grid);
        if let Some((main, cursor)) = self.main.as_mut() {
            main.resize(rows, vec![Cell::default(); cols]);
            fit(main);
            cursor.y = cursor.y.min(rows - 1);
            cursor.x = cursor.x.min(cols - 1);
        }
        (self.cols, self.rows) = (cols, rows);
        self.region = (0, rows - 1);
        self.cursor.x = self.cursor.x.min(cols - 1);
        self.cursor.y = self.cursor.y.min(rows - 1);
        self.cursor.wrap = false;
        self.saved.x = self.saved.x.min(cols - 1);
        self.saved.y = self.saved.y.min(rows - 1);
        self.revision += 1;
    }

    /// Takes in what the shell printed.
    pub fn feed(&mut self, data: &str) {
        for c in data.chars() {
            self.step(c);
        }
        self.revision += 1;
    }

    fn step(&mut self, c: char) {
        match self.state {
            State::Ground => self.ground(c),
            State::Escape => self.escape(c),
            State::Charset => self.state = State::Ground,
            State::Csi => self.csi(c),
            State::Osc | State::Ignore => self.string(c),
        }
    }

    fn ground(&mut self, c: char) {
        match c {
            '\x1b' => self.state = State::Escape,
            '\r' => {
                self.cursor.x = 0;
                self.cursor.wrap = false;
            }
            '\n' | '\x0b' | '\x0c' => self.line_feed(),
            '\x08' => {
                self.cursor.x = self.cursor.x.min(self.cols - 1).saturating_sub(1);
                self.cursor.wrap = false;
            }
            '\t' => {
                self.cursor.x = ((self.cursor.x / 8 + 1) * 8).min(self.cols - 1);
                self.cursor.wrap = false;
            }
            c if (c as u32) < 0x20 || c == '\x7f' => {}
            c => self.print(c),
        }
    }

    fn print(&mut self, c: char) {
        if zero_width(c) {
            return;
        }
        let width = if wide(c) { 2 } else { 1 };
        if self.cursor.wrap || self.cursor.x + width > self.cols {
            if self.autowrap {
                self.cursor.x = 0;
                self.line_feed();
            } else {
                self.cursor.x = self.cols - width;
            }
            self.cursor.wrap = false;
        }
        let (x, y, style) = (self.cursor.x, self.cursor.y, self.cursor.style);
        self.clear_wide(x, y);
        if width == 2 {
            self.clear_wide(x + 1, y);
        }
        let line = &mut self.grid[y];
        line[x] = Cell { ch: c, style, tail: false };
        if width == 2 {
            line[x + 1] = Cell { ch: ' ', style, tail: true };
        }
        if x + width >= self.cols {
            self.cursor.x = self.cols - 1;
            self.cursor.wrap = true;
        } else {
            self.cursor.x = x + width;
        }
    }

    /// Writing over half of a wide character blanks its other half.
    fn clear_wide(&mut self, x: usize, y: usize) {
        let line = &mut self.grid[y];
        if line[x].tail && x > 0 {
            line[x - 1] = Cell { ch: ' ', style: line[x - 1].style, tail: false };
            line[x].tail = false;
        } else if wide(line[x].ch) && x + 1 < line.len() && line[x + 1].tail {
            line[x + 1] = Cell { ch: ' ', style: line[x + 1].style, tail: false };
        }
    }

    fn blank(&self) -> Cell {
        // Erased cells take the background in use, as terminals do.
        Cell { ch: ' ', style: Style { bg: self.cursor.style.bg, ..Style::default() }, tail: false }
    }

    fn keep(&mut self, line: Line) {
        self.scrollback.push_back(line);
        while self.scrollback.len() > SCROLLBACK {
            self.scrollback.pop_front();
        }
    }

    fn line_feed(&mut self) {
        if self.cursor.y == self.region.1 {
            self.scroll_up(1);
        } else if self.cursor.y + 1 < self.rows {
            self.cursor.y += 1;
        }
        self.cursor.wrap = false;
    }

    fn scroll_up(&mut self, n: usize) {
        let (top, bottom) = self.region;
        for _ in 0..n.min(bottom - top + 1) {
            let line = self.grid.remove(top);
            // Only what leaves the top of the whole main screen is history.
            if top == 0 && self.main.is_none() {
                self.keep(line);
            }
            let blank = vec![self.blank(); self.cols];
            self.grid.insert(bottom, blank);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let (top, bottom) = self.region;
        for _ in 0..n.min(bottom - top + 1) {
            self.grid.remove(bottom);
            let blank = vec![self.blank(); self.cols];
            self.grid.insert(top, blank);
        }
    }

    fn escape(&mut self, c: char) {
        self.state = State::Ground;
        match c {
            '[' => {
                self.params.clear();
                self.param_open = false;
                self.private = None;
                self.intermediate = None;
                self.state = State::Csi;
            }
            ']' => {
                self.text.clear();
                self.string_escape = false;
                self.state = State::Osc;
            }
            'P' | '_' | '^' | 'X' => {
                self.string_escape = false;
                self.state = State::Ignore;
            }
            '(' | ')' | '*' | '+' | '#' | '%' => self.state = State::Charset,
            '7' => self.saved = self.cursor,
            '8' => self.cursor = Cursor { x: self.saved.x.min(self.cols - 1), y: self.saved.y.min(self.rows - 1), ..self.saved },
            'D' => self.line_feed(),
            'E' => {
                self.cursor.x = 0;
                self.line_feed();
            }
            'M' => {
                if self.cursor.y == self.region.0 {
                    self.scroll_down(1);
                } else {
                    self.cursor.y = self.cursor.y.saturating_sub(1);
                }
                self.cursor.wrap = false;
            }
            'c' => {
                let (cols, rows) = (self.cols, self.rows);
                let kept = std::mem::take(&mut self.scrollback);
                *self = Screen { scrollback: kept, revision: self.revision, ..Screen::new(cols, rows) };
            }
            // A new escape starts over; anything else (keypad modes and such) is ignored.
            '\x1b' => self.state = State::Escape,
            _ => {}
        }
    }

    fn string(&mut self, c: char) {
        let osc = matches!(self.state, State::Osc);
        let end = c == '\x07' || (self.string_escape && c == '\\');
        if end {
            if osc {
                self.osc();
            }
            self.state = State::Ground;
            return;
        }
        self.string_escape = c == '\x1b';
        if osc && c != '\x1b' && self.text.len() < MAX_TEXT {
            self.text.push(c);
        }
    }

    fn osc(&mut self) {
        let text = std::mem::take(&mut self.text);
        if let Some((kind, rest)) = text.split_once(';') {
            if matches!(kind, "0" | "2") {
                self.title = rest.chars().filter(|c| !c.is_control()).take(200).collect();
            }
        }
    }

    fn csi(&mut self, c: char) {
        match c {
            '0'..='9' => {
                if !self.param_open {
                    self.params.push(0);
                    self.param_open = true;
                }
                if let Some(last) = self.params.last_mut() {
                    *last = last.saturating_mul(10).saturating_add(c as u16 - '0' as u16);
                }
            }
            ';' | ':' => {
                if !self.param_open {
                    self.params.push(0);
                }
                self.param_open = false;
                if self.params.len() > 32 {
                    self.params.truncate(32);
                }
            }
            '?' | '>' | '<' | '=' => self.private = Some(c),
            ' '..='/' => self.intermediate = Some(c),
            '@'..='~' => {
                self.state = State::Ground;
                self.run(c);
            }
            // A control character inside a sequence acts as itself; an escape starts over.
            '\x1b' => self.state = State::Escape,
            c if (c as u32) < 0x20 => self.ground(c),
            _ => self.state = State::Ground,
        }
    }

    /// The nth parameter, with `default` when it was left out or zero.
    fn arg(&self, n: usize, default: usize) -> usize {
        self.params.get(n).map(|v| *v as usize).filter(|v| *v > 0).unwrap_or(default)
    }

    fn run(&mut self, c: char) {
        if self.intermediate.is_some() {
            // `CSI Ps SP q` (cursor shape) and the like: nothing for the grid.
            return;
        }
        if let Some(mark) = self.private {
            if mark == '?' && matches!(c, 'h' | 'l') {
                let on = c == 'h';
                for mode in self.params.clone() {
                    self.mode(mode, on);
                }
            }
            // `CSI > c` and other private questions are left unanswered.
            return;
        }
        let (cols, rows) = (self.cols, self.rows);
        let n = self.arg(0, 1);
        match c {
            'A' => self.cursor.y = self.cursor.y.saturating_sub(n).max(if self.cursor.y >= self.region.0 { self.region.0 } else { 0 }),
            'B' | 'e' => self.cursor.y = (self.cursor.y + n).min(if self.cursor.y <= self.region.1 { self.region.1 } else { rows - 1 }),
            'C' | 'a' => self.cursor.x = (self.cursor.x.min(cols - 1) + n).min(cols - 1),
            'D' => self.cursor.x = self.cursor.x.min(cols - 1).saturating_sub(n),
            'E' => {
                self.cursor.y = (self.cursor.y + n).min(rows - 1);
                self.cursor.x = 0;
            }
            'F' => {
                self.cursor.y = self.cursor.y.saturating_sub(n);
                self.cursor.x = 0;
            }
            'G' | '`' => self.cursor.x = (n - 1).min(cols - 1),
            'd' => self.cursor.y = (n - 1).min(rows - 1),
            'H' | 'f' => {
                self.cursor.y = (n - 1).min(rows - 1);
                self.cursor.x = (self.arg(1, 1) - 1).min(cols - 1);
            }
            'J' => self.erase_display(self.params.first().copied().unwrap_or(0)),
            'K' => self.erase_line(self.params.first().copied().unwrap_or(0)),
            'L' => self.insert_lines(n),
            'M' => self.delete_lines(n),
            'P' => {
                let (x, y) = (self.cursor.x.min(cols - 1), self.cursor.y);
                let blank = self.blank();
                let line = &mut self.grid[y];
                for _ in 0..n.min(cols - x) {
                    line.remove(x);
                    line.push(blank);
                }
            }
            '@' => {
                let (x, y) = (self.cursor.x.min(cols - 1), self.cursor.y);
                let blank = self.blank();
                let line = &mut self.grid[y];
                for _ in 0..n.min(cols - x) {
                    line.pop();
                    line.insert(x, blank);
                }
            }
            'X' => {
                let (x, y) = (self.cursor.x.min(cols - 1), self.cursor.y);
                let blank = self.blank();
                for cell in self.grid[y].iter_mut().skip(x).take(n) {
                    *cell = blank;
                }
            }
            'S' => self.scroll_up(n),
            'T' => self.scroll_down(n),
            'm' => self.sgr(),
            'r' => {
                let top = self.arg(0, 1) - 1;
                let bottom = self.arg(1, rows).min(rows) - 1;
                self.region = if top < bottom { (top, bottom) } else { (0, rows - 1) };
                self.cursor.x = 0;
                self.cursor.y = 0;
            }
            's' => self.saved = self.cursor,
            'u' => self.cursor = Cursor { x: self.saved.x.min(cols - 1), y: self.saved.y.min(rows - 1), ..self.saved },
            'n' => {
                let answer = match self.params.first() {
                    Some(5) => Some("\x1b[0n".to_string()),
                    Some(6) => Some(format!("\x1b[{};{}R", self.cursor.y + 1, self.cursor.x.min(cols - 1) + 1)),
                    _ => None,
                };
                self.reply(answer);
            }
            // What it is: a VT100 with the advanced video option, the customary answer.
            'c' if self.params.first().copied().unwrap_or(0) == 0 => self.reply(Some("\x1b[?1;2c".into())),
            _ => {}
        }
        // Every movement ends a pending wrap; printing and SGR are not movements.
        if !matches!(c, 'm' | 'n' | 'c') {
            self.cursor.wrap = false;
        }
    }

    fn reply(&mut self, answer: Option<String>) {
        if let Some(answer) = answer.filter(|_| self.replies.len() < MAX_REPLIES) {
            self.replies.push(answer);
        }
    }

    fn mode(&mut self, mode: u16, on: bool) {
        match mode {
            1 => self.application_cursor = on,
            6 => {}
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            47 | 1047 | 1049 => {
                if on && self.main.is_none() {
                    let blank = vec![vec![Cell::default(); self.cols]; self.rows];
                    self.main = Some((std::mem::replace(&mut self.grid, blank), self.cursor));
                    if mode != 1049 {
                        // 47 and 1047 keep the cursor where it was.
                    } else {
                        self.cursor = Cursor::default();
                    }
                } else if !on {
                    if let Some((grid, cursor)) = self.main.take() {
                        self.grid = grid;
                        if mode == 1049 {
                            self.cursor = cursor;
                        }
                    }
                }
                self.region = (0, self.rows - 1);
            }
            2004 => self.bracketed_paste = on,
            _ => {}
        }
    }

    fn erase_display(&mut self, how: u16) {
        let (x, y) = (self.cursor.x.min(self.cols - 1), self.cursor.y);
        let blank = self.blank();
        match how {
            0 => {
                self.erase_line(0);
                for line in self.grid.iter_mut().skip(y + 1) {
                    line.fill(blank);
                }
            }
            1 => {
                for line in self.grid.iter_mut().take(y) {
                    line.fill(blank);
                }
                for cell in self.grid[y].iter_mut().take(x + 1) {
                    *cell = blank;
                }
            }
            2 => {
                for line in self.grid.iter_mut() {
                    line.fill(blank);
                }
            }
            // The lines kept, too.
            3 => self.scrollback.clear(),
            _ => {}
        }
    }

    fn erase_line(&mut self, how: u16) {
        let (x, y) = (self.cursor.x.min(self.cols - 1), self.cursor.y);
        let blank = self.blank();
        let line = &mut self.grid[y];
        match how {
            0 => line[x..].fill(blank),
            1 => line[..=x].fill(blank),
            2 => line.fill(blank),
            _ => {}
        }
    }

    fn insert_lines(&mut self, n: usize) {
        let (top, bottom) = self.region;
        let y = self.cursor.y;
        if y < top || y > bottom {
            return;
        }
        for _ in 0..n.min(bottom - y + 1) {
            self.grid.remove(bottom);
            let blank = vec![self.blank(); self.cols];
            self.grid.insert(y, blank);
        }
        self.cursor.x = 0;
    }

    fn delete_lines(&mut self, n: usize) {
        let (top, bottom) = self.region;
        let y = self.cursor.y;
        if y < top || y > bottom {
            return;
        }
        for _ in 0..n.min(bottom - y + 1) {
            self.grid.remove(y);
            let blank = vec![self.blank(); self.cols];
            self.grid.insert(bottom, blank);
        }
        self.cursor.x = 0;
    }

    fn sgr(&mut self) {
        let params = if self.params.is_empty() { vec![0] } else { self.params.clone() };
        let style = &mut self.cursor.style;
        let mut i = 0;
        while i < params.len() {
            let p = params[i];
            match p {
                0 => *style = Style::default(),
                1 => style.bold = true,
                2 => style.dim = true,
                3 => style.italic = true,
                4 => style.underline = true,
                7 => style.inverse = true,
                22 => (style.bold, style.dim) = (false, false),
                23 => style.italic = false,
                24 => style.underline = false,
                27 => style.inverse = false,
                30..=37 => style.fg = Color::Indexed((p - 30) as u8),
                39 => style.fg = Color::Default,
                40..=47 => style.bg = Color::Indexed((p - 40) as u8),
                49 => style.bg = Color::Default,
                90..=97 => style.fg = Color::Indexed((p - 90 + 8) as u8),
                100..=107 => style.bg = Color::Indexed((p - 100 + 8) as u8),
                38 | 48 => {
                    let color = match params.get(i + 1) {
                        Some(5) => {
                            let c = params.get(i + 2).map(|v| Color::Indexed(*v as u8));
                            i += 2;
                            c
                        }
                        Some(2) => {
                            let part = |n: usize| params.get(i + n).copied().unwrap_or(0).min(255) as u8;
                            let c = Some(Color::Rgb(part(2), part(3), part(4)));
                            i += 4;
                            c
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        if p == 38 { style.fg = color } else { style.bg = color }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// A line's characters, without the blanks at its end.
pub fn line_text(line: &Line) -> String {
    let text: String = line.iter().filter(|c| !c.tail).map(|c| c.ch).collect();
    text.trim_end().to_string()
}

/// The 256 colours as red, green and blue, for the eight plain and eight bright ones from the
/// painter's own palette (`base`), and the rest as xterm defines them.
pub fn rgb(index: u8, base: &[(u8, u8, u8); 16]) -> (u8, u8, u8) {
    match index {
        0..=15 => base[index as usize],
        16..=231 => {
            let n = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        _ => {
            let v = 8 + (index - 232) * 10;
            (v, v, v)
        }
    }
}

/// What a key sends to the shell, as an xterm would send it. `key` is a key's name ("enter",
/// "up", "f5", "a"); `text` is what the key types, when it types something.
pub fn key_bytes(key: &str, text: Option<&str>, ctrl: bool, alt: bool, shift: bool, application_cursor: bool) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(cols: usize, rows: usize, data: &str) -> Screen {
        let mut s = Screen::new(cols, rows);
        s.feed(data);
        s
    }

    #[test]
    fn prints_wraps_and_scrolls_keeping_what_left_the_top() {
        let s = screen(10, 3, "hello\r\nworld");
        assert_eq!(s.text(), "hello\nworld\n");
        assert_eq!(s.cursor(), (5, 1));
        // The eleventh character goes to the next line, and not before it arrives.
        let s = screen(10, 3, "0123456789");
        assert_eq!((s.text().as_str(), s.cursor()), ("0123456789\n\n", (9, 0)));
        let s = screen(10, 3, "0123456789ab");
        assert_eq!((s.text().as_str(), s.cursor()), ("0123456789\nab\n", (2, 1)));
        // Past the bottom the top line leaves, and can still be read.
        let s = screen(10, 3, "1\r\n2\r\n3\r\n4\r\n5");
        assert_eq!(s.text(), "3\n4\n5");
        assert_eq!(s.history(), 2);
        assert_eq!(line_text(s.line(0).unwrap()), "5");
        assert_eq!(line_text(s.line(3).unwrap()), "2");
        assert_eq!(line_text(s.line(4).unwrap()), "1");
        assert!(s.line(5).is_none());
        // Backspace and tab move without writing.
        assert_eq!(screen(20, 1, "ab\x08c\td").text(), "ac      d");
    }

    #[test]
    fn what_is_kept_has_a_limit() {
        let mut s = Screen::new(8, 2);
        for n in 0..SCROLLBACK + 50 {
            s.feed(&format!("{n}\r\n"));
        }
        assert_eq!(s.history(), SCROLLBACK);
        // The oldest went first: the newest kept line is the last one that scrolled off.
        assert_eq!(line_text(s.line(2).unwrap()), format!("{}", SCROLLBACK + 48));
        // `CSI 3 J` forgets them.
        s.feed("\x1b[3J");
        assert_eq!(s.history(), 0);
        // A screen is never larger than its limits, whatever is asked.
        assert_eq!(Screen::new(100_000, 100_000).size(), (MAX_COLS, MAX_ROWS));
    }

    #[test]
    fn moves_the_cursor_and_erases() {
        let mut s = screen(10, 4, "aaaaaaaaaa\r\nbbbbbbbbbb\r\ncccccccccc");
        // To row 2, column 4; erase to the end of the line; then the line above, whole.
        s.feed("\x1b[2;4H\x1b[K\x1b[A\x1b[2K");
        assert_eq!(s.text(), "\nbbb\ncccccccccc\n");
        assert_eq!(s.cursor(), (3, 0));
        // Erase from the cursor down, then write at the saved place.
        s.feed("\x1b[3;1H\x1b7\x1b[1;1Hxy\x1b[J\x1b8z");
        assert_eq!(s.text(), "xy\n\nz\n");
        // Insert and delete characters and lines.
        let mut s = screen(6, 3, "abcdef\r\n123456\r\nuvwxyz");
        s.feed("\x1b[1;2H\x1b[2P\x1b[2;2H\x1b[2@\x1b[3;1H\x1b[3X");
        assert_eq!(s.text(), "adef\n1  234\n   xyz");
        s.feed("\x1b[1;1H\x1b[L");
        assert_eq!(s.text(), "\nadef\n1  234");
        s.feed("\x1b[M");
        assert_eq!(s.text(), "adef\n1  234\n");
        // Movements stop at the edges.
        s.feed("\x1b[99B\x1b[99C");
        assert_eq!(s.cursor(), (5, 2));
        s.feed("\x1b[99A\x1b[99D");
        assert_eq!(s.cursor(), (0, 0));
    }

    #[test]
    fn colours_and_styles() {
        let s = screen(20, 1, "\x1b[1;31mR\x1b[0m \x1b[38;5;208mO\x1b[48;2;1;2;3mT\x1b[39;49mN\x1b[7mI\x1b[27;92mB");
        let line = s.line(0).unwrap();
        assert_eq!((line[0].style.fg, line[0].style.bold), (Color::Indexed(1), true));
        assert_eq!(line[1].style, Style::default());
        assert_eq!(line[2].style.fg, Color::Indexed(208));
        assert_eq!((line[3].style.fg, line[3].style.bg), (Color::Indexed(208), Color::Rgb(1, 2, 3)));
        assert_eq!(line[4].style, Style::default());
        assert!(line[5].style.inverse && !line[6].style.inverse);
        assert_eq!(line[6].style.fg, Color::Indexed(10));
        // The cube and the greys, and the painter's own sixteen.
        let base = [(9, 9, 9); 16];
        assert_eq!((rgb(1, &base), rgb(16, &base), rgb(196, &base), rgb(231, &base), rgb(232, &base), rgb(255, &base)), ((9, 9, 9), (0, 0, 0), (255, 0, 0), (255, 255, 255), (8, 8, 8), (238, 238, 238)));
    }

    #[test]
    fn a_scrolling_region_and_the_alternate_screen() {
        // Rows 2–3 scroll; the first and last stay, and nothing of it is history.
        let mut s = screen(5, 4, "top\r\na\r\nb\r\nend\x1b[2;3r\x1b[3;1H\nc");
        assert_eq!(s.text(), "top\nb\nc\nend");
        assert_eq!(s.history(), 0);
        s.feed("\x1b[2;1H\x1bM");
        assert_eq!(s.text(), "top\n\nb\nend");
        // A full-screen program takes the screen and gives it back as it was.
        let mut s = screen(8, 2, "prompt> ");
        s.feed("\x1b[?1049h\x1b[2J\x1b[Heditor\r\nline\r\nmore");
        assert!(s.alternate());
        assert_eq!((s.text().as_str(), s.history()), ("line\nmore", 0));
        s.feed("\x1b[?1049l");
        assert!(!s.alternate());
        assert_eq!((s.text().as_str(), s.cursor()), ("prompt>\n", (7, 0)));
    }

    #[test]
    fn wide_characters_take_two_columns() {
        let mut s = screen(6, 2, "한글ab");
        let line = s.line(1).unwrap();
        assert!(line[0].ch == '한' && line[1].tail && line[2].ch == '글' && line[3].tail && line[4].ch == 'a');
        assert_eq!((s.text().as_str(), s.cursor()), ("한글ab\n", (5, 0)));
        // One that doesn't fit whole goes to the next line.
        s.feed("가");
        assert_eq!(s.text(), "한글ab\n가");
        // Writing over half of one blanks the other half.
        s.feed("\x1b[1;2Hx");
        assert_eq!(s.text(), " x글ab\n가");
        assert!(wide('한') && wide('中') && wide('Ａ') && !wide('a') && !wide('é'));
    }

    #[test]
    fn answers_questions_and_takes_titles_and_modes() {
        let mut s = screen(10, 3, "ab\x1b[6n\x1b[5n\x1b[c");
        assert_eq!(s.take_replies(), ["\x1b[1;3R", "\x1b[0n", "\x1b[?1;2c"]);
        assert!(s.take_replies().is_empty());
        // A flood of questions is answered a few times, not without end.
        s.feed(&"\x1b[6n".repeat(1000));
        assert_eq!(s.take_replies().len(), MAX_REPLIES);
        s.feed("\x1b]0;내 폴더\x07\x1b]2;둘째\x1b\\x");
        assert_eq!((s.title(), s.text().as_str()), ("둘째", "abx\n\n"));
        // Strings it has no use for are swallowed whole, and unknown sequences do nothing.
        s.feed("\x1bPq#0;2;0;0;0\x1b\\\x1b[?2026h\x1b[>4;2m\x1b[2 q\x1b(By");
        assert_eq!(s.text(), "abxy\n\n");
        s.feed("\x1b[?25l\x1b[?1h\x1b[?2004h");
        assert!(!s.cursor_visible && s.application_cursor && s.bracketed_paste);
        s.feed("\x1b[?25h\x1b[?1l\x1b[?2004l");
        assert!(s.cursor_visible && !s.application_cursor && !s.bracketed_paste);
        // A full reset clears the grid and keeps what scrolled off.
        let mut s = screen(4, 1, "a\r\nb\x1b[31m");
        s.feed("\x1bc");
        assert_eq!((s.text().as_str(), s.history(), s.cursor()), ("", 1, (0, 0)));
    }

    #[test]
    fn a_new_size_cuts_and_pads() {
        let mut s = screen(10, 4, "one\r\ntwo\r\nthree");
        s.resize(4, 2);
        // The rows above the cursor that no longer fit are kept; lines are cut, not re-wrapped.
        assert_eq!((s.text().as_str(), s.size(), s.cursor()), ("two\nthre", (4, 2), (3, 1)));
        assert_eq!(line_text(s.line(2).unwrap()), "one");
        s.resize(8, 3);
        assert_eq!((s.text().as_str(), s.cursor()), ("two\nthre\n", (3, 1)));
        // Blank rows under the cursor go before written ones do.
        let mut s = screen(5, 4, "a\r\nb");
        s.resize(5, 2);
        assert_eq!((s.text().as_str(), s.history()), ("a\nb", 0));
    }

    #[test]
    fn keys_as_an_xterm_sends_them() {
        let k = |key, text, ctrl, alt, shift| key_bytes(key, text, ctrl, alt, shift, false);
        assert_eq!(k("a", Some("a"), false, false, false).as_deref(), Some("a"));
        assert_eq!(k("ㅎ", Some("한"), false, false, false).as_deref(), Some("한"));
        assert_eq!(k("enter", None, false, false, false).as_deref(), Some("\r"));
        assert_eq!(k("space", None, false, false, false).as_deref(), Some(" "));
        assert_eq!(k("space", Some(" "), false, false, false).as_deref(), Some(" "));
        assert_eq!(k("space", None, true, false, false).as_deref(), Some("\0"));
        assert_eq!(k("backspace", None, false, false, false).as_deref(), Some("\x7f"));
        assert_eq!(k("c", Some("c"), true, false, false).as_deref(), Some("\x03"));
        assert_eq!(k("d", None, true, false, false).as_deref(), Some("\x04"));
        assert_eq!(k("up", None, false, false, false).as_deref(), Some("\x1b[A"));
        assert_eq!(key_bytes("up", None, false, false, false, true).as_deref(), Some("\x1bOA"));
        assert_eq!(k("right", None, true, false, false).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(k("tab", None, false, false, true).as_deref(), Some("\x1b[Z"));
        assert_eq!(k("b", Some("b"), false, true, false).as_deref(), Some("\x1bb"));
        assert_eq!(k("delete", None, false, false, false).as_deref(), Some("\x1b[3~"));
        assert_eq!(k("f5", None, false, false, false).as_deref(), Some("\x1b[15~"));
        // A key that types nothing and means nothing sends nothing.
        assert_eq!(k("shift", None, false, false, true), None);
        assert_eq!(k("1", Some("1"), true, false, false), None);
    }
}
