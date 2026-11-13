//! What the backend asks of the shell it runs in.
use std::path::PathBuf;

/// A question only the user may answer, shown in a native dialog the page (or an agent) can't
/// draw or click.
pub struct Confirm<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub ok: &'a str,
    pub cancel: &'a str,
}

pub trait Host: Send + Sync {
    /// Pado's data folder (settings, saved tasks, memory, snapshots, task copies).
    fn data_dir(&self) -> Result<PathBuf, String>;
    /// Asks and waits for the answer; never call it on the UI thread. False when declined.
    fn confirm(&self, ask: &Confirm) -> bool;
    /// Tells the screen something happened.
    fn emit(&self, event: &str, payload: serde_json::Value);
}

/// A host with a data folder and no screen: for tests and for runs without a window. It declines
/// every question, as nobody is there to answer.
pub struct DirHost(pub PathBuf);

impl Host for DirHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.0.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    }
    fn emit(&self, _: &str, _: serde_json::Value) {}
}
