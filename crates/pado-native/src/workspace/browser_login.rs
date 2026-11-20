//! Lending a login to a task (pado-core `browserlogin.rs`), as the task header's key menu does it:
//! the user signs in to a site in Pado's personal browser, lends the site to the selected task and
//! takes it back. Lending and taking back wait on browsers, so they run off the UI thread and come
//! back through [`Workspace::login_poll`].
//!
//! Loans end with the task and with Pado: the gate is told which sites are lent when the workspace
//! starts ([`Workspace::login_start`]), and whatever is still lent is taken back as it ends.
use super::Workspace;
use crate::i18n;
use pado_core::browserlogin;
use std::sync::mpsc;

/// The key menu's state.
#[derive(Default)]
pub struct LoginLend {
    /// The sites lent to each task while Pado runs (what the gate asks).
    pub loans: browserlogin::Loans,
    /// The key menu is open.
    pub menu: bool,
    /// The site of the page the task's browser shows, read when the menu opened.
    pub page_site: Option<String>,
    /// A site being lent or taken back now.
    pub busy: Option<String>,
    /// What the last lending or taking back did.
    pub note: String,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
}

/// The site of the page a task's browser window shows, when it has one open on a web site.
fn page_site(browsers: &pado_core::taskbrowser::Browsers, space: &str) -> Option<String> {
    use browserlogin::Devtools;
    let endpoint = pado_core::taskbrowser::endpoint(browsers, space)?;
    let targets = browserlogin::Socket::connect(&endpoint).ok()?.call("Target.getTargets", serde_json::json!({})).ok()?;
    targets["targetInfos"].as_array()?.iter().filter(|t| t["type"] == "page").find_map(|t| browserlogin::site_for(t["url"].as_str()?).ok())
}

impl Workspace {
    /// Tells the gate which sites are lent, and takes back what a Pado that ended badly left lent.
    pub(super) fn login_start(&self) {
        self.gate.set_lent(self.login.loans.gate());
        let (host, browsers, loans) = (self.host.clone(), self.browsers.clone(), self.login.loans.clone());
        std::thread::spawn(move || browserlogin::sweep(&*host, &browsers, &loans));
    }

    /// Pado is ending: every loan is taken back.
    pub(super) fn login_end(&self) {
        browserlogin::take_back_all(&*self.host, &self.browsers, &self.login.loans);
    }

    /// Opens or closes the key menu for the selected task.
    pub fn login_menu_toggle(&mut self) {
        self.login.menu = !self.login.menu;
        self.login.page_site = None;
        if self.login.menu {
            self.login.note.clear();
            if let Some(id) = self.selected.clone() {
                // The task browser's relay, which answers at once, or nothing.
                self.login.page_site = page_site(&self.browsers, &id);
            }
        }
    }

    /// The sites lent to the selected task.
    pub fn login_lent(&self) -> Vec<String> {
        self.selected.as_deref().map(|id| self.login.loans.sites(id)).unwrap_or_default()
    }

    /// Opens Pado's personal browser at a site (or a blank page), for the user to sign in.
    pub fn login_open_personal(&mut self, site: Option<&str>) {
        if let Err(e) = browserlogin::open_personal(&*self.host, site.unwrap_or("")) {
            self.error = i18n::core(&e).into_owned();
        }
    }

    /// Lends the personal browser's login on `site` to the selected task. **The caller has had
    /// the user agree** (the personal browser is read for a moment, and the agent can then read
    /// the site's cookies).
    pub fn login_lend(&mut self, site: String) {
        self.login_run(site, true);
    }

    /// Takes `site` back from the selected task.
    pub fn login_take_back(&mut self, site: String) {
        self.login_run(site, false);
    }

    fn login_run(&mut self, site: String, lend: bool) {
        let Some(id) = self.selected.clone() else { return };
        if self.login.busy.is_some() {
            return;
        }
        let (host, browsers, loans) = (self.host.clone(), self.browsers.clone(), self.login.loans.clone());
        let (tx, rx) = mpsc::channel();
        self.login.busy = Some(site.clone());
        self.login.note.clear();
        self.login.rx = Some(rx);
        std::thread::spawn(move || {
            let done = if lend {
                browserlogin::lend(&*host, &browsers, &loans, &id, &site).map(|(site, n)| i18n::tr!("work.login.lent", site = site, n = n))
            } else {
                browserlogin::take_back(&*host, &browsers, &loans, &id, &site).map(|n| i18n::tr!("work.login.taken_back", site = site, n = n))
            };
            let _ = tx.send(done.map_err(|e| i18n::core(&e).into_owned()));
        });
    }

    /// Whether a lending or taking back has finished (and the screen should change).
    pub(super) fn login_poll(&mut self) -> bool {
        let Some(came) = self.login.rx.as_ref().map(|rx| rx.try_recv()) else { return false };
        let done = match came {
            Ok(done) => done,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(i18n::t("work.login.stopped").into()),
        };
        self.login.rx = None;
        self.login.busy = None;
        match done {
            Ok(note) => self.login.note = note,
            Err(error) => self.error = error,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_menu_opens_and_takes_back_off_the_ui_thread() {
        let mut w = Workspace::new(None).unwrap();
        w.selected = Some("pado-login-test-none".into());
        assert!(w.login_lent().is_empty());
        // Nothing to lend without a task, and the menu reads no page without a browser open.
        w.login_menu_toggle();
        assert!(w.login.menu && w.login.page_site.is_none());
        w.login_menu_toggle();
        assert!(!w.login.menu);
        // Taking back a site that was never lent ends at once and says so.
        w.login_take_back("github.com".into());
        for _ in 0..100 {
            if w.login_poll() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(w.login.busy.is_none() && w.error.is_empty(), "{}", w.error);
        assert!(w.login.note.contains("github.com"));
    }
}
