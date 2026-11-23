//! The five-minute sample: a small Python project Pado carries, unpacked into its data folder and
//! opened with a request already written, so a first turn can be tried end to end: send it, see
//! what the agent changed, fix a line, take it. Four tips go along, one at a time, and each says
//! what to do next; the last offers the ways on (commit, ask for more, put it back).
//!
//! Only in the sample the agent may change files from the start: that holds for its folder and is
//! taken back as soon as another folder is opened.
use super::*;

/// The sample's files, as they are unpacked (and put back when the sample is started again).
pub const SAMPLE_FILES: [(&str, &str); 3] = [
    ("cart.py", include_str!("../../assets/samples/hello/cart.py")),
    ("main.py", include_str!("../../assets/samples/hello/main.py")),
    ("test_cart.py", include_str!("../../assets/samples/hello/test_cart.py")),
];

/// Where the sample is unpacked, in Pado's data folder.
pub fn sample_dir(data: &Path) -> PathBuf {
    data.join("samples").join("hello")
}

/// Puts the sample's files in `dir` as they come, over what an earlier try left. Other files
/// there are left alone.
pub fn write_sample(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for (name, text) in SAMPLE_FILES {
        std::fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Where the sample is, which decides the tip on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourStep {
    /// The request is written: send it.
    Send,
    /// The agent is working on it.
    Working,
    /// The turn is over and its changes are open: take or put back each part.
    Review,
    /// A part was looked at: a line can be changed right there.
    Edit,
    /// Nothing is left to look at: the ways on.
    Next,
}

impl TourStep {
    /// Which of the four tips this is (the agent working shares the first).
    pub fn tip(self) -> usize {
        match self {
            Self::Send | Self::Working => 1,
            Self::Review => 2,
            Self::Edit => 3,
            Self::Next => 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tour {
    pub step: TourStep,
    /// The sample's folder, as opened.
    pub root: PathBuf,
    /// The task the request became.
    pub task: Option<String>,
    /// How many parts the turn's changes had when they were opened.
    hunks: usize,
}

impl Workspace {
    /// Unpacks the sample and opens it with the request written in the box. Its folder, as opened.
    pub fn start_tour(&mut self) -> Result<PathBuf, String> {
        let dir = sample_dir(&self.host.data);
        write_sample(&dir)?;
        self.set_root(dir)?;
        let root = self.root.clone().ok_or(i18n::t("editor.folder.open_first"))?;
        self.writable = true;
        self.writable_for = Some(root.clone());
        self.tour = Some(Tour { step: TourStep::Send, root: root.clone(), task: None, hunks: 0 });
        self.open = true;
        self.view = View::Tasks;
        self.selected = None;
        self.overview = false;
        self.picking = false;
        let text = i18n::t("tour.prompt").to_string();
        let end = text.encode_utf16().count();
        self.input = Some(crate::ai::Prompt { text, selection: end..end, marked: None, multiline: true });
        self.typing = true;
        self.error.clear();
        Ok(root)
    }
    pub fn end_tour(&mut self) {
        self.tour = None;
    }
    /// How many changed parts the open review still holds.
    pub fn hunks_left(&self) -> Option<usize> {
        self.multibuffer.as_ref().map(|m| m.view.files().iter().map(|f| f.review().hunks().len()).sum())
    }
    /// Moves the sample's tip on when what it asked for was done. Called as the window is
    /// redrawn; whether anything changed.
    pub fn advance_tour(&mut self) -> bool {
        let Some(tour) = self.tour.clone() else { return false };
        if self.root.as_deref() != Some(tour.root.as_path()) {
            self.tour = None;
            return true;
        }
        let next = match tour.step {
            TourStep::Send => match self.selected.clone().filter(|id| self.tasks.iter().any(|t| t["id"] == id.as_str())) {
                Some(id) => {
                    if let Some(t) = self.tour.as_mut() {
                        t.task = Some(id);
                    }
                    TourStep::Working
                }
                None => return false,
            },
            TourStep::Working => {
                let Some(id) = tour.task.as_deref() else { return false };
                let ended = self.tasks.iter().find(|t| t["id"] == id).is_some_and(|t| t["state"]["nativeSnapshotEnd"].is_string());
                if self.busy.contains_key(id) || !ended {
                    return false;
                }
                // The turn is over: its changes, part by part.
                self.selected = Some(id.to_string());
                self.open = true;
                self.view = View::Review;
                self.request_review();
                match self.open_multibuffer() {
                    Ok(()) => {
                        let hunks = self.hunks_left().unwrap_or(0);
                        if let Some(t) = self.tour.as_mut() {
                            t.hunks = hunks;
                        }
                        if hunks == 0 { TourStep::Next } else { TourStep::Review }
                    }
                    // Nothing changed: there is nothing to review, only what to do next.
                    Err(_) => TourStep::Next,
                }
            }
            TourStep::Review => {
                let editing = self.multibuffer.as_ref().is_some_and(|m| m.editing.is_some());
                match self.hunks_left() {
                    Some(0) => TourStep::Next,
                    Some(left) if left < tour.hunks || editing => TourStep::Edit,
                    _ => return false,
                }
            }
            TourStep::Edit => match self.hunks_left() {
                Some(0) => TourStep::Next,
                _ => return false,
            },
            TourStep::Next => return false,
        };
        if let Some(t) = self.tour.as_mut() {
            t.step = next;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_is_unpacked_and_put_back_as_it_came() {
        let dir = std::env::temp_dir().join(format!("pado-sample-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_sample(&dir).unwrap();
        std::fs::write(dir.join("cart.py"), "changed").unwrap();
        std::fs::write(dir.join("notes.txt"), "mine").unwrap();
        write_sample(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("cart.py")).unwrap(), SAMPLE_FILES[0].1);
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
        // The request asks for what the sample lacks: total() of an empty cart.
        assert!(SAMPLE_FILES[0].1.contains("def total(items)") && SAMPLE_FILES[0].1.contains("max("));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_are_allowed_in_the_sample_only_and_its_tips_follow_the_turn() {
        let mut w = Workspace::new(None).unwrap();
        assert!(!w.writable);
        let sample = w.start_tour().unwrap();
        assert!(w.writable && w.tour.is_some());
        assert_eq!(w.root.as_deref(), Some(sample.as_path()));
        assert!(w.input.as_ref().is_some_and(|i| i.text == i18n::t("tour.prompt")));
        // Another folder: read-only again, and the tips go.
        let other = std::env::temp_dir().join(format!("pado-sample-other-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        w.set_root(other.clone()).unwrap();
        assert!(!w.writable && w.writable_for.is_none());
        assert!(w.advance_tour() && w.tour.is_none());
        // Back in the sample on one's own: as the user left it.
        w.set_root(sample).unwrap();
        assert!(!w.writable);
        // Turned on by hand elsewhere, it stays on: that is the user's choice, not the sample's.
        w.writable = true;
        w.set_root(other.clone()).unwrap();
        assert!(w.writable);
        w.writable = false;
        the_tips_follow_the_turn(&mut w);
        let _ = std::fs::remove_dir_all(&other);
    }

    /// One workspace for both: they share the sample's folder.
    fn the_tips_follow_the_turn(w: &mut Workspace) {
        let root = w.start_tour().unwrap();
        assert_eq!(w.tour.as_ref().map(|t| t.step), Some(TourStep::Send));
        // Nothing sent yet: the first tip stays.
        assert!(!w.advance_tour());
        // Sent: a task, working.
        w.tasks = vec![json!({"id": "t1", "state": {"status": "running"}})];
        w.selected = Some("t1".into());
        assert!(w.advance_tour());
        assert_eq!(w.tour.as_ref().map(|t| (t.step, t.task.clone())), Some((TourStep::Working, Some("t1".into()))));
        // Still working: nothing moves.
        assert!(!w.advance_tour());
        // Over, with nothing on record to review: straight to what comes next.
        w.tasks[0]["state"]["nativeSnapshotEnd"] = json!("tree");
        assert!(w.advance_tour());
        assert_eq!(w.tour.as_ref().map(|t| t.step), Some(TourStep::Next));
        assert_eq!((TourStep::Send.tip(), TourStep::Working.tip(), TourStep::Edit.tip(), TourStep::Next.tip()), (1, 1, 3, 4));
        assert_eq!(w.root.as_deref(), Some(root.as_path()));
    }
}
