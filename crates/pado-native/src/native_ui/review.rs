//! The review view: what the task's last turn changed, file by file.
use super::*;

impl Editor {
    /// The review view: what the task's last turn changed, file by file.
    pub(super) fn review_view(&self, v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let p = pal();
        let review = w.review.clone();
        let (review_files, revert_armed) = (w.review_files.clone(), w.revert_armed.clone());
        let (folder_files, folder_total) = (w.folder_files.clone(), w.folder_total);
        // The last file put back, when it belongs to the task on screen.
        let revert_undo = w.revert_undo.as_ref().filter(|(task, ..)| w.selected.as_deref() == Some(task.as_str())).map(|(_, path, _)| path.clone());
        let (some, whole) = (!review_files.is_empty(), revert_armed.as_deref() == Some(""));
        let any_later = review_files.iter().any(|file| file.later);
        // The turn's changes open as one multibuffer below: the list of files gives way to it.
        let multi_open = w.multibuffer.as_ref().is_some_and(|m| w.selected.as_deref() == Some(m.task.as_str()));
        v.child(div().flex().items_center().gap(px(6.)).child(ui::ghost("native-review-refresh", "변경 다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                w.request_review();
            }
            cx.notify();
        })))
        .when(some && !multi_open, |v| v.child(ui::secondary("native-review-multi", "멀티버퍼로 검토").tooltip(ui::tip("바뀐 파일의 구역을 한 곳에 펼쳐요. 구역마다 수락하거나 되돌리고, 줄을 눌러 바로 고쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open_multibuffer(cx)))))
        .when(some, |v| {
            let label = if whole && any_later { "뒤에 고친 것도 사라져요 · 한 번 더" } else if whole { "한 번 더 누르면 모두 되돌려요" } else { "차례 전체 되돌리기" };
            let btn = if whole { ui::destructive("native-review-revert-all", label) } else { ui::secondary("native-review-revert-all", label) };
            v.child(btn.tooltip(ui::tip("이 차례가 바꾼 파일을 모두 차례 전으로 돌려요. 바로 뒤에 취소할 수 있어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                match w.revert_turn() {
                    Ok(()) => w.error.clear(),
                    Err(e) => w.error = e,
                }
            }
            cx.notify();
        })))
        }))
        // Nothing to say (no task chosen): no empty line where the words would be.
        .when(!review.is_empty(), |v| v.child(div().text_size(px(12.5)).line_height(px(19.)).text_color(c(p.fg2)).child(review.clone())))
        .when_some(revert_undo, |v, path| v.child(div().flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.ok)).child(if path.is_empty() { "이 차례의 변경을 모두 차례 전으로 되돌렸어요.".to_string() } else { format!("{path}을(를) 차례 전으로 되돌렸어요.") }))
            .child(ui::secondary("native-review-undo", "되돌린 것 취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    if let Err(e) = w.undo_revert() {
                        w.error = e;
                    }
                }
                cx.notify();
            })))))
        .children(review_files.into_iter().filter(|_| !multi_open).enumerate().map(|(i, file)| {
            let armed = revert_armed.as_deref() == Some(file.path.as_str()) && !file.path.is_empty();
            let path = file.path.clone();
            let what = match file.status.as_str() { "A" => "새 파일", "D" => "지운 파일", _ => "고친 파일" };
            div().flex().flex_col().gap(px(5.))
                // The path on a line of its own: beside the note and the button it broke in two.
                .child(div().font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(if file.later { p.warn } else { p.fg3 })).child(if file.later { format!("{what} · 뒤에 또 바뀜") } else { what.to_string() }))
                    .child({
                        let label = if armed && file.later { "뒤에 고친 것도 사라져요 · 한 번 더" } else if armed { "한 번 더 누르면 되돌려요" } else { "이 파일 되돌리기" };
                        let btn = if armed { ui::destructive(("native-review-revert", i), label) } else { ui::ghost(("native-review-revert", i), label) };
                        btn.tooltip(ui::tip(match file.status.as_str() { "A" => "이 차례가 만든 파일을 지워요. 바로 뒤에 취소할 수 있어요", "D" => "이 차례가 지운 파일을 되살려요. 바로 뒤에 취소할 수 있어요", _ => "이 파일을 차례 전의 내용으로 돌려요. 바로 뒤에 취소할 수 있어요" })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.revert_file(&path) {
                                Ok(()) => w.error.clear(),
                                Err(e) => w.error = e,
                            }
                        }
                        cx.notify();
                    }))
                    }))
                .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child("글이 아니거나 너무 길어서 차이를 보여 줄 수 없어요.") } else { diff_block(&file.diff) })
        }))
        // What the folder has not committed, apart from the turn above. Shown, not put
        // back from here: these may be the user's own work.
        .when(folder_total > 0, |v| v
            .child(div().pt(px(8.)).flex().flex_col().gap(px(3.))
                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if some { format!("커밋하지 않은 다른 변경 {folder_total}개") } else { format!("폴더에서 커밋하지 않은 변경 {folder_total}개") }))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if folder_total > folder_files.len() { format!("마지막 커밋과 견준 것이에요 · 앞의 {}개만 보여요", folder_files.len()) } else { "마지막 커밋과 견준 것이에요".to_string() })))
            .children(folder_files.into_iter().map(|file| {
                let what = match file.status.as_str() { "A" => "새 파일", "D" => "지운 파일", _ => "고친 파일" };
                div().flex().flex_col().gap(px(5.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(what)))
                    .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child("글이 아니거나 너무 길어서 차이를 보여 줄 수 없어요.") } else { diff_block(&file.diff) })
            })))
    }
}
