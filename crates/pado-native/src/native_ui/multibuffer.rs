//! Several files' changes in one scrolling view, each part kept or put back on its own. Nothing
//! yet: its place is under the review view (`multibuffer_view`, called from `render_workspace`).
use super::*;

impl Editor {
    /// The changes under review as one buffer. Nothing yet: what comes in goes out as it was.
    pub(super) fn multibuffer_view(&self, v: Stateful<Div>, _cx: &mut Context<Self>) -> Stateful<Div> {
        v
    }
}
