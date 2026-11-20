//! Themes and snippets taken from VS Code extensions: looking in Open VSX or in the extension
//! folders of the editors on this computer, taking one in the background, and the kept list.
//! What is read and kept is `pado_core::vsix`; Open VSX is asked through `crate::vsixfetch`.
use crate::i18n;
use super::*;
use pado_core::vsix::{Imported, Listing, Local};

/// The field the composer types an Open VSX search into while the settings are shown.
pub const VSX_FIELD: &str = "vsx";

/// What came back from work in the background.
enum Came {
    Found(Vec<Listing>),
    Local(Vec<Local>),
    Kept(Imported),
}

#[derive(Default)]
pub struct Imports {
    /// Open VSX's answer to the last search.
    pub found: Vec<Listing>,
    /// The other editors' extensions with a theme or snippets; None until looked for.
    pub local: Option<Vec<Local>>,
    /// What is being done in the background, in a line.
    pub busy: Option<String>,
    /// The extension just taken, with what of it could not be.
    pub last: Option<Imported>,
    rx: Option<std::sync::mpsc::Receiver<Result<Came, String>>>,
}

impl Imports {
    /// Forgets what the last look found and took, so a new one is not shown under the old answer.
    fn clear(&mut self) {
        self.found.clear();
        self.local = None;
        self.last = None;
    }
}

/// A line for one part not taken, in the screen's language.
pub fn skipped_line(s: &pado_core::vsix::Skipped) -> String {
    use pado_core::vsix::Why;
    let why = match s.why {
        Why::Code => i18n::t("settings.themes.skip.code"),
        Why::Contribution => i18n::t("settings.themes.skip.contribution"),
        Why::TmTheme => i18n::t("settings.themes.skip.tmtheme"),
        Why::Unreadable => i18n::t("settings.themes.skip.unreadable"),
    };
    format!("{} · {why}", s.what)
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

impl Workspace {
    fn import_work(&mut self, doing: String, work: impl FnOnce() -> Result<Came, String> + Send + 'static) {
        let (send, receive) = std::sync::mpsc::channel();
        self.imports.busy = Some(doing);
        self.imports.rx = Some(receive);
        std::thread::spawn(move || {
            let _ = send.send(work());
        });
    }
    /// Looks in Open VSX; with no words, its most downloaded themes. Not in offline mode.
    pub fn search_open_vsx(&mut self, query: &str) {
        if crate::vsixfetch::offline() {
            self.error = i18n::t("settings.themes.offline").into();
            return;
        }
        let query = query.trim().to_string();
        self.imports.clear();
        self.import_work(i18n::t("settings.themes.searching").into(), move || crate::vsixfetch::search(&query).map(Came::Found));
    }
    /// Fetches one extension from Open VSX, checks it and keeps its themes and snippets.
    pub fn take_open_vsx(&mut self, item: Listing) {
        let data = self.host.data.clone();
        self.import_work(i18n::tr!("settings.themes.taking", v = item.name), move || {
            let (taken, sha) = crate::vsixfetch::fetch(&item)?;
            pado_core::vsix::save(&data, &taken, "openvsx", Some(sha)).map(Came::Kept)
        });
    }
    /// Looks through the other editors' extension folders. Allowed offline.
    pub fn look_local(&mut self) {
        self.imports.clear();
        self.import_work(i18n::t("settings.themes.looking").into(), || Ok(Came::Local(home().map(|h| pado_core::vsix::find_local(&h)).unwrap_or_default())));
    }
    /// Keeps the themes and snippets of an extension another editor has.
    pub fn take_local(&mut self, local: Local) {
        let data = self.host.data.clone();
        self.import_work(i18n::tr!("settings.themes.taking", v = local.name), move || {
            let taken = pado_core::vsix::extract(&local.path)?;
            pado_core::vsix::save(&data, &taken, local.editor, None).map(Came::Kept)
        });
    }
    /// Removes a kept extension; a theme of it in use gives way to Pado Ink.
    pub fn remove_import(&mut self, id: &str) {
        let in_use = pado_core::vsix::list(&self.host.data).iter().find(|i| i.id == id).is_some_and(|i| i.themes.iter().any(|t| crate::theme::imported() == Some(t.label.as_str())));
        if in_use {
            if let Err(error) = crate::theme::set(&self.host.data, false) {
                self.error = error;
            }
        }
        if let Err(error) = pado_core::vsix::remove(&self.host.data, id) {
            self.error = i18n::core(&error).into_owned();
        }
        if self.imports.last.as_ref().is_some_and(|i| i.id == id) {
            self.imports.last = None;
        }
    }
    /// Whether work in the background came back; true when the screen changed.
    pub fn poll_imports(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(came) = self.imports.rx.as_ref().map(|rx| rx.try_recv()) else { return false };
        let came = match came {
            Ok(came) => came,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(i18n::t("settings.themes.stopped").into()),
        };
        self.imports.rx = None;
        self.imports.busy = None;
        match came {
            Ok(Came::Found(found)) => self.imports.found = found,
            Ok(Came::Local(local)) => self.imports.local = Some(local),
            Ok(Came::Kept(kept)) => self.imports.last = Some(kept),
            Err(error) => self.error = i18n::core(&error).into_owned(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_look_does_not_show_under_the_last_answer() {
        let mut w = Workspace::new(None).unwrap();
        w.imports.found = vec![Listing { id: "a.b".into(), name: "B".into(), description: String::new(), version: "1".into(), downloads: 0, verified: false, download: String::new(), sha256: None }];
        w.imports.local = Some(vec![]);
        w.look_local();
        assert!(w.imports.found.is_empty() && w.imports.local.is_none() && w.imports.last.is_none());
        for _ in 0..500 {
            if w.poll_imports() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(w.imports.local.is_some() && w.imports.found.is_empty());
    }
}
