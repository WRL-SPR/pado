//! Which files are open and what the folder holds: the tabs along the top and the tree down the
//! side, as lists a shell can draw. A folder is read only when it is opened in the tree, so a
//! project with a huge `node_modules` costs nothing until someone looks inside it.
//!
//! The tree is laid out the way JetBrains' project view is, which people who use it praise: a
//! run of folders that each hold only the next is one line (`src/main/java`), and a file that
//! git sees as changed or new is coloured, with the folders above it. Taken from how that view
//! behaves and what its documentation says; none of its code was read.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most entries of one folder the tree shows; a folder with more says how many were left out.
pub const FOLDER_SHOWN: usize = 2000;

/// The open files, in the order of their tabs.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Tabs {
    paths: Vec<PathBuf>,
    active: Option<usize>,
}

fn same(a: &Path, b: &Path) -> bool {
    // As Windows sees paths: either slash, any case.
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    norm(a) == norm(b)
}

impl Tabs {
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn active(&self) -> Option<&Path> {
        self.active.and_then(|i| self.paths.get(i)).map(PathBuf::as_path)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn position(&self, path: &Path) -> Option<usize> {
        self.paths.iter().position(|p| same(p, path))
    }

    /// Makes `path` the active tab: the one it already has, or a new one right after the active.
    pub fn open(&mut self, path: &Path) -> usize {
        let at = match self.position(path) {
            Some(at) => at,
            None => {
                let at = self.active.map_or(self.paths.len(), |i| i + 1);
                self.paths.insert(at, path.to_path_buf());
                at
            }
        };
        self.active = Some(at);
        at
    }

    pub fn activate(&mut self, index: usize) -> Option<&Path> {
        if index < self.paths.len() {
            self.active = Some(index);
        }
        self.active()
    }

    /// Closes a tab. The tab that takes its place is active afterwards: the one to its right, or
    /// the last one when it was the last. Returns the path that was closed.
    pub fn close(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.paths.len() {
            return None;
        }
        let closed = self.paths.remove(index);
        self.active = match self.active {
            _ if self.paths.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) => Some(a.min(self.paths.len() - 1)),
            None => None,
        };
        Some(closed)
    }

    /// A file or folder was given a new path: its tab, and the tabs of files inside it, follow,
    /// staying where they were along the top.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        for path in &mut self.paths {
            if same(path, from) {
                *path = to.to_path_buf();
            } else if let Ok(rest) = path.strip_prefix(from) {
                *path = to.join(rest);
            }
        }
    }

    /// The tab `by` places along, going round at the ends.
    pub fn step(&mut self, by: isize) -> Option<&Path> {
        let n = self.paths.len() as isize;
        if n > 0 {
            let at = self.active.map_or(0, |a| a as isize);
            self.active = Some((at + by).rem_euclid(n) as usize);
        }
        self.active()
    }
}

/// What git says of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Modified,
    /// New: added, or not yet known to git.
    Added,
    Conflict,
}

/// A path as changes are looked up by: forward slashes, lower case.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// The changes in the output of `git status --porcelain=v1 -z`, by path under `root`.
pub fn parse_status(root: &Path, output: &str) -> HashMap<String, Change> {
    let mut out = HashMap::new();
    let mut parts = output.split('\0');
    while let Some(entry) = parts.next() {
        let Some((code, path)) = entry.split_at_checked(3).filter(|(c, p)| c.len() == 3 && !p.is_empty()) else { continue };
        let (x, y) = (code.as_bytes()[0], code.as_bytes()[1]);
        // A rename or copy is followed by the name it had; that one is gone.
        if x == b'R' || x == b'C' {
            parts.next();
        }
        let change = match (x, y) {
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Change::Conflict,
            (b'?', _) | (b'A', _) => Change::Added,
            // A deleted file has no row to colour, but the folder it was in has changed.
            _ => Change::Modified,
        };
        out.insert(key(&root.join(path)), change);
    }
    out
}

/// What git says has changed under `root`; empty when the folder isn't in a repository or git
/// isn't there. Runs git and waits for it: call it off the window's thread.
fn git_command(root: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    // A folder's .git/config can name a program for `core.fsmonitor`, which `git status` would
    // run every few seconds just because the folder is open.
    command.arg("-C").arg(root).args(["-c", "core.fsmonitor=false"]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashing up behind the editor.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// `file` as the repository's last commit has it, for showing what changed since. None when it is
/// not in a repository, not in the commit, or not text.
pub fn head_text(file: &Path) -> Option<String> {
    let (dir, name) = (file.parent()?, file.file_name()?.to_str()?);
    let mut command = git_command(dir);
    command.args(["show", &format!("HEAD:./{name}")]);
    let out = command.output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

pub fn git_changes(root: &Path) -> HashMap<String, Change> {
    let mut command = git_command(root);
    command.args(["status", "--porcelain=v1", "-z", "--untracked-files=all"]);
    // Paths come relative to the repository's top, which may be above `root`.
    let top = git_command(root).args(["rev-parse", "--show-toplevel"]).output().ok().filter(|o| o.status.success()).map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    match (command.output(), top) {
        (Ok(out), Some(top)) if out.status.success() => parse_status(&top, &String::from_utf8_lossy(&out.stdout)),
        _ => HashMap::new(),
    }
}

/// One line of the tree as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    /// For a run of folders that each hold only the next, all of them: `src/main/java`.
    pub name: String,
    /// What git says of the file, or of something inside the folder.
    pub change: Option<Change>,
    /// How far in: 0 for what is directly in the folder.
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
    /// Not an entry but the line after a folder's last shown one, when it holds more than
    /// [`FOLDER_SHOWN`]: how many it leaves out. Its path is the folder's.
    pub left_out: usize,
}

#[derive(Clone, Debug)]
struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
}

/// The folder as a tree, with the folders the user has opened.
#[derive(Default)]
pub struct Tree {
    root: PathBuf,
    open: HashSet<PathBuf>,
    /// What each opened folder held when it was last read.
    read: HashMap<PathBuf, Vec<Entry>>,
    /// How many entries of a folder that was read were left out, for the folders with too many.
    left_out: HashMap<PathBuf, usize>,
    changes: HashMap<String, Change>,
}

/// A folder that holds nothing but one folder is shown with it, as one line; so is that one.
fn compact(mut entry: Entry) -> Entry {
    for _ in 0..12 {
        let mut inside = std::fs::read_dir(&entry.path).into_iter().flatten().flatten();
        let (Some(only), None) = (inside.next(), inside.next()) else { break };
        if !only.file_type().is_ok_and(|t| t.is_dir()) {
            break;
        }
        entry.name = format!("{}/{}", entry.name, only.file_name().to_string_lossy());
        entry.path = only.path();
    }
    entry
}

/// What `dir` holds, as the tree shows it, and how many entries were left out past [`FOLDER_SHOWN`].
fn list(dir: &Path) -> (Vec<Entry>, usize) {
    let mut entries: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Git's own folder is never something to edit.
            (name != ".git").then(|| Entry { folder: e.file_type().is_ok_and(|t| t.is_dir()), path: e.path(), name })
        })
        .map(|e| if e.folder { compact(e) } else { e })
        .collect();
    // Folders first, then by name whatever its case.
    entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let left_out = entries.len().saturating_sub(FOLDER_SHOWN);
    entries.truncate(FOLDER_SHOWN);
    (entries, left_out)
}

impl Tree {
    pub fn new(root: &Path) -> Tree {
        let mut tree = Tree { root: root.to_path_buf(), ..Default::default() };
        tree.read_folder(root.to_path_buf());
        tree
    }

    fn read_folder(&mut self, dir: PathBuf) {
        let (entries, left_out) = list(&dir);
        if left_out > 0 {
            self.left_out.insert(dir.clone(), left_out);
        } else {
            self.left_out.remove(&dir);
        }
        self.read.insert(dir, entries);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Opens a folder in the tree, or closes it. A folder is read when it opens, so what changed
    /// on disk since shows the next time it is opened.
    pub fn toggle(&mut self, folder: &Path) {
        if !self.open.remove(folder) {
            self.read_folder(folder.to_path_buf());
            self.open.insert(folder.to_path_buf());
        }
    }

    /// Reads again every folder that is showing (a file was saved, created or removed).
    pub fn refresh(&mut self) {
        let showing: Vec<PathBuf> = self.read.keys().filter(|d| **d == self.root || self.open.contains(*d)).cloned().collect();
        self.read.retain(|d, _| showing.contains(d));
        self.left_out.retain(|d, _| showing.contains(d));
        for dir in showing {
            self.read_folder(dir);
        }
    }

    /// Opens every folder between the root and `file`, so the file's row is showing.
    pub fn reveal(&mut self, file: &Path) {
        let mut dir = self.root.clone();
        // Down one row at a time: the row on the way may stand for several folders.
        for _ in 0..64 {
            let Some(next) = self.read.get(&dir).and_then(|entries| entries.iter().find(|e| e.folder && file.starts_with(&e.path) && file != e.path)).map(|e| e.path.clone()) else { break };
            if !self.open.contains(&next) {
                self.toggle(&next);
            }
            dir = next;
        }
    }

    /// What git says has changed, from [`git_changes`]; shown on the rows from now on. Whether
    /// that is not what it said before (a commit, a new file, a file put back).
    pub fn set_changes(&mut self, changes: HashMap<String, Change>) -> bool {
        let moved = self.changes != changes;
        self.changes = changes;
        moved
    }

    /// What git says of the file at `path`, when it says anything.
    pub fn change_at(&self, path: &Path) -> Option<Change> {
        self.changes.get(&key(path)).copied()
    }

    fn change_of(&self, entry: &Entry) -> Option<Change> {
        let k = key(&entry.path);
        if !entry.folder {
            return self.changes.get(&k).copied();
        }
        // A folder takes after what is inside it: a conflict first, new only when all of it is new.
        let prefix = format!("{k}/");
        let mut inside = self.changes.iter().filter(|(p, _)| p.starts_with(&prefix)).map(|(_, c)| *c).peekable();
        inside.peek()?;
        let all: Vec<Change> = inside.collect();
        Some(if all.contains(&Change::Conflict) { Change::Conflict } else if all.iter().all(|c| *c == Change::Added) { Change::Added } else { Change::Modified })
    }

    /// The tree as the lines to draw, top to bottom.
    pub fn rows(&self) -> Vec<Row> {
        let mut out = vec![];
        self.walk(&self.root, 0, &mut out);
        out
    }

    fn walk(&self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        for e in self.read.get(dir).into_iter().flatten() {
            let open = e.folder && self.open.contains(&e.path);
            out.push(Row { path: e.path.clone(), name: e.name.clone(), change: self.change_of(e), depth, folder: e.folder, open, left_out: 0 });
            if open {
                self.walk(&e.path, depth + 1, out);
            }
        }
        if let Some(&left_out) = self.left_out.get(dir) {
            out.push(Row { path: dir.to_path_buf(), name: String::new(), change: None, depth, folder: false, open: false, left_out });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tabs: &Tabs) -> String {
        tabs.paths().iter().enumerate().map(|(i, p)| format!("{}{}", p.display(), if tabs.active_index() == Some(i) { "*" } else { "" })).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_file_has_one_tab_and_a_new_one_opens_beside_the_active() {
        let mut t = Tabs::default();
        t.open(Path::new("a"));
        t.open(Path::new("b"));
        t.open(Path::new("c"));
        assert_eq!(names(&t), "a b c*");
        // Opening a file again goes to its tab; the same file however it is spelled.
        t.open(Path::new("A"));
        assert_eq!(names(&t), "a* b c");
        t.open(Path::new("d"));
        assert_eq!(names(&t), "a d* b c");
        assert_eq!(t.step(1).map(|p| p.to_path_buf()), Some(PathBuf::from("b")));
        assert_eq!(t.step(-3).map(|p| p.to_path_buf()), Some(PathBuf::from("c")));
        assert_eq!(t.step(1).map(|p| p.to_path_buf()), Some(PathBuf::from("a")));
    }

    #[test]
    fn tabs_follow_a_rename() {
        let mut tabs = Tabs::default();
        for p in ["/p/src/a.rs", "/p/src/deep/b.rs", "/p/c.rs"] {
            tabs.open(Path::new(p));
        }
        tabs.renamed(Path::new("/p/src"), Path::new("/p/lib"));
        tabs.renamed(Path::new("/p/c.rs"), Path::new("/p/d.rs"));
        assert_eq!(tabs.paths(), [PathBuf::from("/p/lib/a.rs"), PathBuf::from("/p/lib/deep/b.rs"), PathBuf::from("/p/d.rs")]);
        assert_eq!(tabs.active(), Some(Path::new("/p/d.rs")));
    }

    #[test]
    fn closing_a_tab_leaves_its_neighbour_active() {
        let mut t = Tabs::default();
        for p in ["a", "b", "c", "d"] {
            t.open(Path::new(p));
        }
        t.activate(1);
        assert_eq!(t.close(1), Some(PathBuf::from("b")));
        assert_eq!(names(&t), "a c* d");
        // A tab before the active one: the active file stays the same.
        t.close(0);
        assert_eq!(names(&t), "c* d");
        t.activate(1);
        t.close(1);
        assert_eq!(names(&t), "c*");
        t.close(0);
        assert_eq!((names(&t).as_str(), t.active()), ("", None));
        assert_eq!(t.close(0), None);
    }

    #[test]
    fn the_tree_reads_a_folder_when_it_is_opened_and_lists_folders_first() {
        let root = std::env::temp_dir().join(format!("pado-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["src/ui", ".git", "docs"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["README.md", "b.rs", "A.rs", "src/main.rs", "src/ui/panel.rs", ".git/HEAD"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let mut tree = Tree::new(&root);
        let show = |tree: &Tree| tree.rows().iter().map(|r| format!("{}{}{}", "  ".repeat(r.depth), r.name, if r.folder { if r.open { "/-" } else { "/+" } } else { "" })).collect::<Vec<_>>();
        // Git's folder isn't shown; folders come first; names sort without regard to case.
        assert_eq!(show(&tree), ["docs/+", "src/+", "A.rs", "b.rs", "README.md"]);
        tree.toggle(&root.join("src"));
        assert_eq!(show(&tree), ["docs/+", "src/-", "  ui/+", "  main.rs", "A.rs", "b.rs", "README.md"]);
        // Showing a file opens the folders on the way to it.
        tree.toggle(&root.join("src"));
        tree.reveal(&root.join("src/ui/panel.rs"));
        assert_eq!(show(&tree)[..4], ["docs/+", "src/-", "  ui/-", "    panel.rs"]);
        // What changed on disk shows after a refresh.
        std::fs::write(root.join("src/new.rs"), "x").unwrap();
        std::fs::remove_file(root.join("b.rs")).unwrap();
        tree.refresh();
        let rows = show(&tree);
        assert!(rows.contains(&"  new.rs".to_string()) && !rows.contains(&"b.rs".to_string()), "{rows:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn folders_that_hold_only_a_folder_are_one_line_and_changes_colour_the_way_up() {
        let root = std::env::temp_dir().join(format!("pado-tree2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["src/main/java/app", "src/test", "lib/one/two"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["src/main/java/app/Main.java", "src/main/java/app/Util.java", "src/test/T.java", "lib/one/two/x.rs", "top.rs"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let mut tree = Tree::new(&root);
        let show = |tree: &Tree| tree.rows().iter().map(|r| format!("{}{}{}", "  ".repeat(r.depth), r.name, r.change.map(|c| format!(" <{c:?}>")).unwrap_or_default())).collect::<Vec<_>>();
        // `lib/one/two` is one line; `src` holds two things, so it stands alone.
        assert_eq!(show(&tree), ["lib/one/two", "src", "top.rs"]);
        // Showing a file opens each line on the way, however many folders it stands for.
        tree.reveal(&root.join("src/main/java/app/Util.java"));
        assert_eq!(show(&tree), ["lib/one/two", "src", "  main/java/app", "    Main.java", "    Util.java", "  test", "top.rs"]);
        // What git reports, as it prints it: a change, a new file, a rename, a conflict.
        let status = "\u{20}M src/main/java/app/Main.java\0?? lib/one/two/x.rs\0R  src/test/T.java\0src/test/Old.java\0UU top.rs\0";
        let changes = parse_status(&root, status);
        assert_eq!(changes.len(), 4);
        tree.set_changes(changes);
        tree.toggle(&root.join("lib/one/two"));
        assert_eq!(
            show(&tree),
            ["lib/one/two <Added>", "  x.rs <Added>", "src <Modified>", "  main/java/app <Modified>", "    Main.java <Modified>", "    Util.java", "  test <Modified>", "top.rs <Conflict>"]
        );
        // The same again is no news; a commit that leaves nothing changed is.
        assert!(!tree.set_changes(parse_status(&root, status)));
        assert!(tree.set_changes(HashMap::new()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_last_commits_text_of_a_file_is_read_and_nothing_outside_one() {
        let root = std::env::temp_dir().join(format!("pado-head-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.py"), "x = 1\n").unwrap();
        // Not a repository yet.
        assert_eq!(head_text(&root.join("src/a.py")), None);
        let git = |args: &[&str]| { git_command(&root).args(args).output().unwrap(); };
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "-m", "one"]);
        std::fs::write(root.join("src/a.py"), "x = 2\n").unwrap();
        std::fs::write(root.join("src/new.py"), "y\n").unwrap();
        assert_eq!(head_text(&root.join("src/a.py")).as_deref(), Some("x = 1\n"));
        assert_eq!(head_text(&root.join("src/new.py")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_with_too_many_entries_says_how_many_it_leaves_out() {
        let root = std::env::temp_dir().join(format!("pado-tree-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("big")).unwrap();
        for i in 0..FOLDER_SHOWN + 5 {
            std::fs::write(root.join("big").join(format!("f{i}")), "").unwrap();
        }
        std::fs::write(root.join("top.rs"), "").unwrap();
        let mut tree = Tree::new(&root);
        // A folder that fits has no such line.
        assert!(tree.rows().iter().all(|r| r.left_out == 0));
        tree.toggle(&root.join("big"));
        let rows = tree.rows();
        assert_eq!(rows.len(), 2 + FOLDER_SHOWN + 1);
        let more = &rows[1 + FOLDER_SHOWN];
        assert_eq!((more.left_out, more.depth, more.path.clone()), (5, 1, root.join("big")));
        assert_eq!(rows.last().unwrap().name, "top.rs");
        // Closed again, the line goes with the folder's entries.
        tree.toggle(&root.join("big"));
        assert!(tree.rows().iter().all(|r| r.left_out == 0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_folders_git_config_does_not_run_a_program_when_its_changes_are_read() {
        let root = std::env::temp_dir().join(format!("pado-fsmonitor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&root).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(root.join("a.rs"), "x").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "a"]);
        // A folder that came with its .git (an archive, a shared drive) and a program in its config.
        let marker = root.join("ran.txt");
        git(&["config", "core.fsmonitor", &format!("echo ran > '{}'; false", marker.to_string_lossy().replace('\\', "/"))]);
        std::fs::write(root.join("a.rs"), "y").unwrap();
        assert_eq!(git_changes(&root).len(), 1);
        assert!(!marker.exists());
        // Plain `git status` runs it: the check above is the real one.
        git(&["status", "--porcelain"]);
        assert!(marker.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
