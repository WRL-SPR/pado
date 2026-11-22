//! Pado's editor without a window (ROADMAP.md, "편집기 기본기"): the text of a file, the edits
//! made to it with their undo, and how its code is coloured. A shell draws what this crate says
//! and sends it keystrokes; nothing here knows a window, a font or a toolkit, so every shell
//! edits the same way and the rules can be tested without one.
//!
//! Written from the documentation of ropey, tree-sitter and similar. No editor's source was read for it.
pub mod buffer;
pub mod comment;
pub mod edit;
pub mod files;
pub mod fold;
pub mod hunk;
pub mod multibuffer;
pub mod search;
pub mod snippet;
pub mod cursors;
pub mod syntax;
pub mod workspace;

pub use buffer::Buffer;
pub use cursors::Sel;
pub use hunk::{Hunk, Review};
pub use multibuffer::{MultiBuffer, Source};
pub use syntax::{Kind, Span, Syntax};
pub use workspace::{Change, Row, Tabs, Tree};
