//! Under a comparison's scorecard: what its own checks are doing (`workspace::compare`), how many
//! it started, since cross reviews use another agent's account, and a switch to turn them off.
use crate::i18n;
use super::*;

impl Editor {
    pub(super) fn auto_check_line(&self, cx: &mut Context<Self>) -> Option<Div> {
        let w = self.workspace.as_ref()?;
        let p = pal();
        let (on, running, tests, reviews) = w.auto_check_state();
        let said = if !on {
            i18n::t("compare.auto.off").to_string()
        } else if running > 0 {
            i18n::tr!("compare.auto.running", count = running, max = crate::workspace::compare::AT_ONCE)
        } else {
            i18n::t("compare.auto.idle").to_string()
        };
        Some(div().flex().flex_col().gap(px(2.)).text_size(px(12.)).line_height(px(18.))
            .child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w(px(0.)).text_color(c(if running > 0 { p.fg2 } else { p.fg3 })).child(said))
                .child(ui::ghost("native-auto-check", if on { i18n::t("compare.auto.off.btn") } else { i18n::t("compare.auto.on.btn") }).tooltip(ui::tip(i18n::t("compare.auto.setting.desc"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.put_setting(crate::workspace::compare::AUTO_CHECK_KEY, serde_json::json!(!on));
                        // Turned on: the candidates waiting are looked at now.
                        w.auto_check();
                    }
                    cx.notify();
                }))))
            .when(tests + reviews > 0, |v| v.child(div().text_color(c(p.fg4)).child(i18n::tr!("compare.auto.usage", tests = tests, reviews = reviews)))))
    }
}
