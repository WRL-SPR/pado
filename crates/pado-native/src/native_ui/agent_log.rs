//! A task's raw log: the lines its agent sent (JSON, as they came), for when the conversation
//! leaves out a detail someone needs to find a fault or report one. Kept in memory for this
//! window only, the last [`LOG_LINES`] of each task, with what looks like a credential masked as
//! it comes in (`activity::mask_secrets`), so what is shown and copied never holds one.
use crate::i18n;
use super::*;
use std::collections::{HashMap, VecDeque};

/// How many of a task's latest lines are kept.
pub const LOG_LINES: usize = 300;
/// How much of one line is kept, in characters.
const LINE_CHARS: usize = 4000;

#[derive(Default, Debug)]
pub struct RawLog {
    lines: HashMap<String, VecDeque<String>>,
    /// The log of the selected task is shown under its conversation.
    pub open: bool,
}

impl RawLog {
    /// Keeps a line the agent of `task` sent, masked and then cut: cut first, a credential across
    /// the cut would be too short to be seen as one, and its start would be kept.
    pub fn push(&mut self, task: &str, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let masked = pado_core::activity::mask_secrets(line).replace('\n', " ");
        let kept = self.lines.entry(task.to_string()).or_default();
        kept.push_back(masked.chars().take(LINE_CHARS).collect());
        while kept.len() > LOG_LINES {
            kept.pop_front();
        }
    }
    pub fn len(&self, task: &str) -> usize {
        self.lines.get(task).map_or(0, VecDeque::len)
    }
    /// The task's kept lines, oldest first, one per line: what is shown and copied.
    pub fn text(&self, task: &str) -> String {
        self.lines.get(task).map(|l| l.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }
}

impl Editor {
    /// The selected task's raw log: a button that shows it, and, shown, its lines with a copy button.
    pub(super) fn agent_log_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let w = self.workspace.as_ref()?;
        let id = w.selected.clone()?;
        let p = pal();
        let (open, count) = (w.agent_log.open, w.agent_log.len(&id));
        let toggle = ui::ghost("native-agent-log", if open { i18n::t("agent_log.hide.btn") } else { i18n::t("agent_log.btn") }).tooltip(ui::tip(i18n::t("agent_log.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                w.agent_log.open = !w.agent_log.open;
            }
            cx.notify();
        }));
        let head = div().flex().items_center().gap(px(6.)).child(toggle).when(open, |v| v.child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("agent_log.lines", count = count))));
        if !open {
            return Some(head);
        }
        let text = w.agent_log.text(&id);
        let copied = text.clone();
        Some(div().flex().flex_col().gap(px(6.))
            .child(head.when(count > 0, |v| v.child(ui::secondary("native-agent-log-copy", i18n::t("agent_log.copy.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            })))))
            .child(ui::muted(i18n::tr!("agent_log.note", count = LOG_LINES)).text_size(px(11.5)))
            .child(div().id("native-agent-log-lines").max_h(px(320.)).overflow_y_scroll().px(px(9.)).py(px(7.)).rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg2))
                .when(count == 0, |v| v.child(i18n::t("agent_log.empty")))
                .children(text.lines().map(|l| div().whitespace_normal().child(l.to_string())).collect::<Vec<_>>())))
    }
}

#[cfg(test)]
mod tests {
    use super::{LINE_CHARS, LOG_LINES, RawLog};

    #[test]
    fn what_looks_like_a_credential_is_masked_and_only_the_last_lines_are_kept() {
        let mut log = RawLog::default();
        let key = format!("ghp_{}", "a".repeat(36));
        log.push("t1", &format!("{{\"type\":\"tool\",\"command\":\"export TOKEN={key}\"}}"));
        log.push("t1", r#"{"type":"text","text":"hello"}"#);
        log.push("t1", "   ");
        let text = log.text("t1");
        assert!(!text.contains(&key), "the key is never kept: {text}");
        assert!(text.contains("***") && text.ends_with(r#"{"type":"text","text":"hello"}"#));
        assert_eq!((log.len("t1"), log.len("t2"), log.text("t2")), (2, 0, String::new()));
        // A line with newlines in it stays one line; a long one is cut.
        log.push("t2", &format!("a\nb{}", "x".repeat(LINE_CHARS * 2)));
        assert_eq!(log.text("t2").lines().count(), 1);
        assert!(log.text("t2").chars().count() <= LINE_CHARS);
        for i in 0..LOG_LINES + 25 {
            log.push("t3", &format!("{{\"n\":{i}}}"));
        }
        assert_eq!(log.len("t3"), LOG_LINES);
        assert!(log.text("t3").starts_with("{\"n\":25}"));
        // A credential across the cut: none of it is kept.
        log.push("t4", &format!("{} {key}", "x".repeat(LINE_CHARS - 13)));
        assert!(!log.text("t4").contains(&key[..12]), "the start of the key is kept: {}", log.text("t4"));
    }
}
