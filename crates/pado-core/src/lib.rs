//! Pado's backend, apart from any window. The Tauri app and the native shell both sit on this
//! crate, so nothing here may name Tauri, a webview or a UI toolkit. What the backend needs from
//! the shell around it (where data lives, asking the user, telling the screen) comes through
//! [`Host`].
//!
//! Moving in module by module (ROADMAP.md, "가벼움 목표와 네이티브 전환"); what is still in
//! `src-tauri/src` has not moved yet.
pub mod activity;
pub mod agent;
pub mod agentcursor;
pub mod board;
pub mod browserlogin;
pub mod appstate;
pub mod checkpoint;
pub mod crossreview;
pub mod dispatch;
pub mod filenotify;
pub mod limits;
pub mod lspinstall;
pub mod chartlayout;
pub mod decision;
pub mod desktop;
pub mod flows;
pub mod folders;
pub mod gate;
pub mod host;
pub mod import;
pub mod library;
pub mod market;
pub mod memory;
pub mod migrate;
pub mod net;
pub mod places;
pub mod proc;
pub mod profiles;
pub mod pty;
pub mod pty_daemon;
pub mod registry;
pub mod servers;
pub mod skills;
pub mod space;
pub mod storage;
pub mod taskbrowser;
pub mod taskstore;
pub mod team_mcp;
pub mod testrun;
pub mod trial;
pub mod turnfiles;
#[cfg(feature = "update")]
pub mod updater;
pub mod url;
#[cfg(feature = "vsix")]
pub mod vsix;
pub mod worktree;

pub use host::{Confirm, DirHost, Host};
