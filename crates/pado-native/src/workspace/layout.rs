//! Where the workbench's tabs and panes are, kept across runs (docs/competitive-plan.md, M3): per
//! folder, in the app state (`pado_core::appstate`), written a second after it stops changing and
//! off the window's thread. The window also tells the workspace here where the user is, for the
//! recent-work block put before a message (`pado_core::activity`).
use super::*;
use crate::Editor;
use gpui::Context;
use pado_core::appstate::{self, WorkspaceLayout};

/// The workbench's view as the layout names it, and back.
fn view_name(view: View) -> &'static str {
    match view {
        View::Tasks => "tasks",
        View::Agents => "agents",
        View::Board => "board",
        View::Chart => "chart",
        View::Review => "review",
        View::Memory => "memory",
        View::Settings => "settings",
    }
}

fn view_named(name: &str) -> Option<View> {
    [View::Tasks, View::Agents, View::Board, View::Chart, View::Review, View::Memory, View::Settings].into_iter().find(|v| view_name(*v) == name)
}

/// A file's path as kept: inside the folder relative to it with forward slashes, else whole.
fn kept_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| path.to_string_lossy().to_string())
}

impl Editor {
    fn layout_folder(&self) -> Option<PathBuf> {
        self.tree.as_ref().map(|t| t.root().to_path_buf())
    }

    /// Puts back what the last run left open in this folder: its tabs with their cursors, the
    /// sizes of the panes, the workbench's view. A file named on the command line stays in front.
    pub(crate) fn restore_layout(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.layout_folder() else { return };
        let Some(kept) = self.workspace.as_ref().and_then(|w| appstate::layout(&*w.host, &root.to_string_lossy())) else { return };
        if let Some(w) = self.workspace.as_mut() {
            if let Some(view) = view_named(&kept.view) {
                w.view = view;
            }
            w.terminals_kept = kept.terminals.clone();
        }
        // Within what dragging the dividers allows.
        if let Some(width) = kept.side_width {
            self.side_width = width.clamp(170., 520.);
        }
        if let Some(height) = kept.terminal_height {
            self.terminal_height = height.clamp(120., 900.);
        }
        let named = self.path.clone();
        for tab in &kept.tabs {
            let path = root.join(&tab.path);
            if !path.is_file() || named.as_ref().is_some_and(|n| pado_lsp::same_file(n, &path)) {
                continue;
            }
            self.load(path, cx);
            let line = (tab.line as usize).min(self.text().len_lines().saturating_sub(1));
            self.head = self.offset(line, tab.column as usize);
            self.anchor = self.head;
            self.scroll = (tab.scroll as f32).min(line as f32);
        }
        let front = named.or_else(|| kept.active.and_then(|i| kept.tabs.get(i)).map(|t| root.join(&t.path)).filter(|p| p.is_file()));
        if let Some(front) = front {
            self.load(front, cx);
        }
        let now = self.current_layout();
        if let Some(w) = self.workspace.as_mut() {
            w.layout_last = now;
        }
    }

    /// The layout as it is now, for the open folder.
    fn current_layout(&self) -> Option<WorkspaceLayout> {
        let root = self.layout_folder()?;
        let w = self.workspace.as_ref()?;
        let tabs = self
            .tabs
            .paths()
            .iter()
            .map(|path| {
                // The file in front has its cursor in the editor; the others keep theirs aside.
                let (text, head, scroll) = match self.parked.get(path) {
                    Some(doc) if self.path.as_ref() != Some(path) => (doc.buffer.text(), doc.head, doc.scroll),
                    _ => (self.text(), self.head, self.scroll),
                };
                let head = head.min(text.len_chars());
                let line = text.char_to_line(head);
                appstate::Tab { path: kept_path(&root, path), line: line as u32, column: (head - text.line_to_char(line)) as u32, scroll: scroll.max(0.) as u32 }
            })
            .collect();
        let terminals = self.terminals.iter().map(|t| appstate::Terminal { cwd: t.cwd.clone(), shell: t.shell.clone(), title: t.title().to_string() }).collect();
        Some(WorkspaceLayout {
            folder: root.to_string_lossy().to_string(),
            tabs,
            active: self.tabs.active_index(),
            side_width: Some(self.side_width),
            panel_width: Some(self.panel_width),
            terminal_height: Some(self.terminal_height),
            view: view_name(w.view).into(),
            terminals,
            used: 0,
        })
    }

    /// Looked in on with the window's other work (`tick`): a changed layout waits a second and is
    /// then written off this thread; and the workspace learns where the user is.
    pub(crate) fn keep_layout(&mut self) {
        self.end_closed_terminals();
        let place = self.layout_folder().zip(self.path.clone()).map(|(root, path)| {
            let (line, _) = self.position(self.head);
            let (a, b) = (self.position(self.anchor.min(self.head)).0, self.position(self.anchor.max(self.head)).0);
            let place = pado_core::activity::Place { path: kept_path(&root, &path), line: line as u32 + 1, selection: (self.anchor != self.head).then_some((a as u32 + 1, b as u32 + 1)) };
            let errors = self.problems.iter().filter(|d| d.severity == 1).map(|d| pado_core::activity::Diagnostic { line: d.line + 1, message: d.message.clone() }).collect();
            (place, errors)
        });
        let now = self.current_layout();
        let Some(w) = self.workspace.as_mut() else { return };
        w.place = place;
        if let Some(layout) = now.filter(|l| w.layout_last.as_ref() != Some(l)) {
            w.layout_last = Some(layout.clone());
            w.layout_saver.changed(&layout.folder.clone(), layout, std::time::Instant::now());
        }
        if let Some((folder, layout)) = w.layout_saver.due(std::time::Instant::now()) {
            let host = w.host.clone();
            std::thread::spawn(move || {
                let _ = appstate::save_layout(&*host, &folder, layout);
            });
        }
    }

    /// The window is closing: what waits is written now.
    pub(crate) fn flush_layout(&mut self) {
        let Some(w) = self.workspace.as_mut() else { return };
        if let Some((folder, layout)) = w.layout_saver.flush() {
            let _ = appstate::save_layout(&*w.host, &folder, layout);
        }
    }

    /// The user saved a file: it is among their recent edits, and a task that read it is told.
    pub(crate) fn note_saved(&mut self, path: &Path) {
        let Some(root) = self.layout_folder() else { return };
        let Some(w) = self.workspace.as_mut() else { return };
        let kept = kept_path(&root, path);
        w.activity.record_edit(now(), &kept, &[]);
        w.files.record_write("user", &[(kept, vec![])]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn views_and_paths_are_kept_as_names() {
        for view in [View::Tasks, View::Agents, View::Board, View::Chart, View::Review, View::Memory, View::Settings] {
            assert!(view_named(view_name(view)) == Some(view));
        }
        assert!(view_named("나중에 생긴 화면").is_none());
        let root = Path::new("C:/p");
        assert_eq!(kept_path(root, Path::new("C:/p/src/a.rs")), "src/a.rs");
        assert_eq!(kept_path(root, Path::new("D:/x/b.rs")), "D:/x/b.rs");
    }
}
