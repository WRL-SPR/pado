//! Where the workbench's tabs and panes are, kept across runs. Nothing yet: what is restored at
//! start goes here (`restore_layout`, called from `main`).
use super::*;

impl Workspace {
    /// Puts back what the last run left open. Nothing is kept yet.
    pub fn restore_layout(&mut self) {}
}
