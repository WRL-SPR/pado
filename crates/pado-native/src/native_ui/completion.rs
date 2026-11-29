//! The completion list and the help with a call's arguments, drawn over the editor where the
//! cursor is (`crate::completion` holds what they show). The list goes under the cursor's line
//! with the chosen item's documentation beside it; the help goes above the line. Both stay
//! inside the window.
use crate::completion::{self, Tint};
use crate::md::{self, Block};
use super::*;

/// One row of the list, in pixels.
const ROW: f32 = 22.;

fn tint(t: Tint) -> u32 {
    let p = pal();
    match t {
        Tint::Function => theme::remap(0x61afef),
        Tint::Field => theme::remap(0xe5c07b),
        Tint::Variable => theme::remap(0xe06c75),
        Tint::Type => theme::remap(0x56b6c2),
        Tint::Keyword => theme::remap(0xc678dd),
        Tint::Snippet => theme::remap(0x98c379),
        Tint::Plain => p.fg3,
    }
}

/// Documentation, read as the little Markdown servers write.
fn doc_view(text: &str) -> Div {
    let p = pal();
    // A rule (`---`) between the signature and the words is the gap between blocks here.
    let rule = |l: &str| l.trim().len() >= 3 && l.trim().chars().all(|c| c == '-' || c == '*' || c == '_');
    let text = text.lines().map(|l| if rule(l) { "" } else { l }).collect::<Vec<_>>().join("\n");
    div().flex().flex_col().gap(px(6.)).children(md::blocks(&text).into_iter().map(move |block| match block {
        Block::Text(t) => div().text_color(c(p.fg2)).child(md::inline(&t)),
        Block::Heading(t) => div().font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg)).child(md::inline(&t)),
        Block::Item(t) => div().text_color(c(p.fg2)).child(format!("• {}", md::inline(&t))),
        Block::Code(code, _) => div().px(px(6.)).py(px(4.)).rounded(px(4.)).bg(c(p.sunken)).font(font(ui::MONO)).text_color(c(p.fg2)).child(code),
    }))
}

impl Editor {
    /// Where the cursor is drawn, in the window: its line's top, its bottom, and its left.
    fn cursor_point(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let bounds = self.bounds?;
        let (line, col) = self.position(self.head);
        let (_, shaped) = self.shown.iter().find(|(l, _)| *l == line)?;
        let byte = crate::drawn_line(self.text(), line).char_indices().nth(col).map_or(shaped.len(), |(i, _)| i);
        let top = bounds.top() + self.line_height * (self.folds.row_of(line) as f32 - self.scroll.floor());
        Some((top, top + self.line_height, bounds.left() + px(crate::gutter()) + shaped.x_for_index(byte)))
    }

    /// The list (or word that it is coming) and the help, for the frame being drawn.
    pub(crate) fn completion_overlay(&self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        let Some((top, bottom, left)) = self.cursor_point() else { return out };
        let p = pal();
        let size = theme::editor_prefs().font_size - 1.;
        if let Some(h) = &self.completion.help
            && let Some(s) = h.help.signatures.get(h.help.active)
        {
            let active = s.active.and_then(|a| s.params.get(a)).cloned();
            // The label as one text that wraps inside the box (a long one, like `print`'s, ran past
            // it in pieces), the parameter being typed in bold. Its range counts characters.
            let byte = |i: usize| s.label.char_indices().nth(i).map_or(s.label.len(), |(b, _)| b);
            let now = active.map(|r| byte(r.start)..byte(r.end)).filter(|r| r.start < r.end);
            let label = StyledText::new(s.label.clone()).with_highlights(now.map(|r| (r, HighlightStyle { color: Some(c(p.fg).into()), font_weight: Some(FontWeight::BOLD), ..Default::default() })));
            let count = h.help.signatures.len();
            let doc = s.doc.lines().find(|l| !l.trim().is_empty() && !l.starts_with("```")).map(md::inline);
            out.push(
                deferred(anchored().anchor(Corner::BottomLeft).position(point(left - px(8.), top - px(2.))).snap_to_window_with_margin(px(8.)).child(
                    div().id("signature-help").occlude().max_w(px(560.)).px(px(8.)).py(px(5.)).flex().flex_col().gap(px(3.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).shadow_md()
                        .child(div().flex().font(font(ui::MONO)).text_size(px(size)).text_color(c(p.fg2))
                            .when(count > 1, |v| v.child(div().flex_none().pr(px(8.)).text_color(c(p.fg4)).child(format!("{}/{count}", h.help.active + 1))))
                            .child(div().flex_1().min_w(px(0.)).child(label)))
                        .when_some(doc, |v, d| v.child(div().text_size(px(12.)).text_color(c(p.fg3)).child(d))),
                ))
                .with_priority(1)
                .into_any_element(),
            );
        }
        let Some(list) = &self.completion.list else { return out };
        let at = point(left - px(26.), bottom + px(2.));
        if list.loading(std::time::Instant::now()) {
            out.push(
                deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(
                    div().occlude().px(px(10.)).py(px(4.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("editor.completion.loading")),
                ))
                .with_priority(2)
                .into_any_element(),
            );
            return out;
        }
        if !list.open() {
            return out;
        }
        let rows = list.shown.iter().enumerate().skip(list.top).take(completion::ROWS).map(|(row, &index)| {
            let e = &list.entries[index];
            let (mark, t) = completion::kind_mark(e.item.kind);
            let chosen = row == list.selected;
            div().id(("completion-row", row)).h(px(ROW)).flex_none().px(px(6.)).flex().items_center().gap(px(6.)).rounded(px(4.))
                .when(chosen, |v| v.bg(c(p.hover)))
                .cursor(CursorStyle::PointingHand)
                .child(div().w(px(16.)).flex_none().text_center().text_color(c(tint(t))).child(mark))
                .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().font(font(ui::MONO)).text_color(c(if chosen { p.fg } else { p.fg2 })).child(e.item.label.clone()))
                .when(!e.item.detail.is_empty(), |v| v.child(div().max_w(px(150.)).flex_shrink().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(11.)).text_color(c(p.fg4)).child(e.item.detail.lines().next().unwrap_or_default().to_string())))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.completion_pick(row, cx);
                }))
        });
        let chosen = list.chosen().map(|e| (e.item.detail.clone(), e.item.doc.clone())).filter(|(detail, doc)| !detail.is_empty() || !doc.is_empty());
        let height = px(ROW * list.shown.len().min(completion::ROWS) as f32 + 8.);
        let more = list.shown.len() > completion::ROWS;
        out.push(
            deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(
                div().occlude().flex().items_start().gap(px(4.)).text_size(px(size))
                    .child(div().id("completion-list").w(px(340.)).h(height).p(px(4.)).flex().flex_col().rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).shadow_md()
                        .children(rows)
                        .when(more, |v| v.tooltip(ui::tip_owned(i18n::tr!("editor.completion.more", n = list.shown.len())))))
                    // The chosen item's documentation, beside the list.
                    .when_some(chosen, |v, (detail, doc)| v.child(div().id("completion-doc").w(px(320.)).max_h(px(ROW * completion::ROWS as f32 + 8.)).overflow_y_scroll().px(px(10.)).py(px(8.)).flex().flex_col().gap(px(6.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).shadow_md().text_size(px(12.))
                        .when(!detail.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_color(c(p.fg)).child(detail)))
                        .when(!doc.is_empty(), |v| v.child(doc_view(&doc))))),
            ))
            .with_priority(2)
            .into_any_element(),
        );
        out
    }
}
