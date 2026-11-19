//! Next-edit providers: models that see what was just changed and the code around the cursor, and
//! write those few lines again as they should be next. Two formats, each written here from what
//! its makers published: Sweep's (the one `scripts/completion-eval.mjs --mode edit` measures) and
//! Zeta 2.1's (its model card's prompt format: suffix, prefix, middle; marked editable region).
use std::time::Duration;
use super::provider::{CancelToken, CompletionKind, CompletionProvider, CompletionReply, CompletionReq, Failure, Kind, Link};

/// The stretch around the cursor a model writes again: `above` whole lines before the cursor's
/// line, that line, and `below` lines after. Byte offsets: where it starts in the prefix and where
/// it ends in the suffix (after the last line's line break).
pub fn region(req: &CompletionReq, above: usize, below: usize) -> (usize, usize) {
    let from = req.prefix.match_indices('\n').rev().nth(above).map_or(0, |(at, _)| at + 1);
    let to = req.suffix.match_indices('\n').nth(below).map_or(req.suffix.len(), |(at, _)| at + 1);
    (from, to)
}

/// Where a reply goes: the region's characters before and after the cursor.
fn replace(req: &CompletionReq, from: usize, to: usize, text: String) -> CompletionReply {
    let mut text = text;
    // A model that drops the region's last line break would join it to the next line.
    if req.suffix[..to].ends_with('\n') && !text.ends_with('\n') {
        text.push('\n');
    }
    CompletionReply { text, kind: CompletionKind::Replace { back: req.prefix[from..].chars().count(), ahead: req.suffix[..to].chars().count() } }
}

/// What was just changed, as the index gives it (`-` lines then `+` lines), split back in two.
fn before_after(diff: &str) -> (String, String) {
    let pick = |mark: char| diff.lines().filter_map(|l| l.strip_prefix(mark)).collect::<Vec<_>>().join("\n");
    (pick('-'), pick('+'))
}

/// The most of the file above the region a prompt carries, in bytes.
const ABOVE_BYTES: usize = 3000;

fn tail(text: &str, most: usize) -> &str {
    let mut at = text.len().saturating_sub(most);
    while !text.is_char_boundary(at) {
        at += 1;
    }
    // From a line's start.
    match text[at..].find('\n') {
        Some(nl) if at > 0 => &text[at + nl + 1..],
        _ => &text[at..],
    }
}

/// Sweep's next-edit models, as they were trained (their `run_model.py`): other files, then the
/// recent changes as `original:`/`updated:`, then the window as it was and as it is, and the model
/// writes it as it will be.
pub struct Sweep {
    pub url: String,
    pub model: String,
}

/// Lines of code shown around the cursor, the same as the measurement used.
const SWEEP_WINDOW: usize = 12;

impl Sweep {
    pub fn prompt(req: &CompletionReq) -> (String, usize, usize) {
        let (from, to) = region(req, SWEEP_WINDOW, SWEEP_WINDOW);
        let window = format!("{}{}", &req.prefix[from..], &req.suffix[..to]);
        let mut parts: Vec<String> = vec![];
        for (name, text) in req.extra.iter().filter(|(name, _)| !name.ends_with(".diff")) {
            parts.push(format!("<|file_sep|>{name}"));
            parts.push(text.clone());
        }
        for (name, text) in req.extra.iter().filter(|(name, _)| name.ends_with(".diff")) {
            let (original, updated) = before_after(text);
            parts.extend([format!("<|file_sep|>{name}"), "original:".into(), original, "updated:".into(), updated]);
        }
        // The window before the last change is not kept; as it is now stands for both.
        let window = window.trim_end_matches('\n');
        parts.extend([format!("<|file_sep|>original/{}", req.path), window.to_string(), format!("<|file_sep|>current/{}", req.path), window.to_string(), format!("<|file_sep|>updated/{}", req.path)]);
        (parts.join("\n"), from, to)
    }
    pub fn read(answer: &str) -> String {
        let answer = answer.strip_prefix('\n').unwrap_or(answer);
        answer.split("<|file_sep|>").next().unwrap_or("").split("</s>").next().unwrap_or("").to_string()
    }
}

impl CompletionProvider for Sweep {
    fn label(&self) -> String {
        Link { kind: Kind::Sweep, url: self.url.clone(), model: self.model.clone() }.label()
    }
    fn remote(&self) -> bool {
        reqwest::Url::parse(&self.url).map_or(true, |u| !super::local(&u))
    }
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        let (prompt, from, to) = Sweep::prompt(req);
        let answer = super::provider::raw_completion(&self.url, &self.model, &prompt, None, 512, &["<|file_sep|>", "</s>"], Duration::from_secs(5), cancel)?;
        Ok(replace(req, from, to, Sweep::read(&answer)))
    }
}

/// Zeta 2.1 (Apache-2.0), in the format its model card shows: the suffix part first (left empty:
/// the code after the region goes in the target file's part), then the prefix part with related
/// files and the edit history each under `<filename>`, then the target file with the region to
/// write again between `<|marker_1|>` and `<|marker_2|>` and the cursor as `<|user_cursor|>`;
/// the model answers with the region again, between the same two marks.
pub struct Zeta {
    pub url: String,
    pub model: String,
}

/// Lines above and below the cursor's line that the model may write again.
const ZETA_AROUND: usize = 3;
/// Lines of code after the region shown before the closing mark.
const ZETA_AFTER: usize = 12;

impl Zeta {
    pub fn prompt(req: &CompletionReq) -> (String, usize, usize) {
        let (from, to) = region(req, ZETA_AROUND, ZETA_AROUND);
        let mut out = String::from("<[fim-suffix]>\n<[fim-prefix]>");
        for (name, text) in req.extra.iter().filter(|(name, _)| !name.ends_with(".diff")) {
            out.push_str(&format!("<filename>{name}\n{}\n", text.trim_end_matches('\n')));
        }
        let history: Vec<&(String, String)> = req.extra.iter().filter(|(name, _)| name.ends_with(".diff")).collect();
        if !history.is_empty() {
            out.push_str("<filename>edit_history\n");
            for (name, text) in history {
                let file = name.trim_end_matches(".diff");
                out.push_str(&format!("--- a/{file}\n+++ b/{file}\n{}\n", text.trim_end_matches('\n')));
            }
        }
        let after = &req.suffix[to..];
        let shown_after = after.match_indices('\n').nth(ZETA_AFTER.saturating_sub(1)).map_or(after, |(at, _)| &after[..at + 1]);
        out.push_str(&format!(
            "<filename>{}\n{}<|marker_1|>{}<|user_cursor|>{}<|marker_2|>{}<|marker_3|>\n<[fim-middle]>",
            req.path,
            tail(&req.prefix[..from], ABOVE_BYTES),
            &req.prefix[from..],
            &req.suffix[..to],
            shown_after.trim_end_matches('\n'),
        ));
        (out, from, to)
    }
    /// The region as the model wrote it: between the marks, without the cursor's.
    pub fn read(answer: &str) -> String {
        let body = answer.split_once("<|marker_1|>").map_or(answer, |(_, rest)| rest);
        let body = body.split("<|marker_").next().unwrap_or("");
        body.replace("<|user_cursor|>", "")
    }
}

impl CompletionProvider for Zeta {
    fn label(&self) -> String {
        Link { kind: Kind::Zeta, url: self.url.clone(), model: self.model.clone() }.label()
    }
    fn remote(&self) -> bool {
        reqwest::Url::parse(&self.url).map_or(true, |u| !super::local(&u))
    }
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        let (prompt, from, to) = Zeta::prompt(req);
        // An 8B model: slower than the small ones, so it is given longer.
        let answer = super::provider::raw_completion(&self.url, &self.model, &prompt, None, 384, &["<|marker_2|>", "<[fim-suffix]>", "<|endoftext|>"], Duration::from_secs(6), cancel)?;
        Ok(replace(req, from, to, Zeta::read(&answer)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req() -> CompletionReq {
        CompletionReq {
            path: "src/cart.rs".into(),
            prefix: "use crate::price;\n\nfn a() {}\n\npub fn checkout(items: &[u32]) -> u32 {\n    let 합 = tot".into(),
            suffix: "\n    합\n}\n\nfn b() {}\n".into(),
            extra: vec![("src/price.rs".into(), "pub fn total(items: &[u32]) -> u32".into()), ("src/cart.rs.diff".into(), "-pub fn checkout() {\n+pub fn checkout(items: &[u32]) -> u32 {".into())],
            lines: 1,
            sensitive: false,
        }
    }

    #[test]
    fn the_region_is_whole_lines_around_the_cursor() {
        let r = req();
        let (from, to) = region(&r, 1, 1);
        assert_eq!(&r.prefix[from..], "pub fn checkout(items: &[u32]) -> u32 {\n    let 합 = tot");
        assert_eq!(&r.suffix[..to], "\n    합\n");
        // Near the start and the end of a file: as far as there is.
        let short = CompletionReq { prefix: "x".into(), suffix: "y".into(), ..Default::default() };
        assert_eq!(region(&short, 3, 3), (0, 1));
    }

    #[test]
    fn zeta_prompt_follows_the_model_cards_format() {
        let (prompt, from, to) = Zeta::prompt(&req());
        assert!(prompt.starts_with("<[fim-suffix]>\n<[fim-prefix]><filename>src/price.rs\npub fn total(items: &[u32]) -> u32\n<filename>edit_history\n--- a/src/cart.rs\n+++ b/src/cart.rs\n-pub fn checkout() {\n+pub fn checkout(items: &[u32]) -> u32 {\n<filename>src/cart.rs\n"), "{prompt}");
        assert!(prompt.contains("<filename>src/cart.rs\nuse crate::price;\n\n<|marker_1|>fn a() {}\n\npub fn checkout(items: &[u32]) -> u32 {\n    let 합 = tot<|user_cursor|>\n    합\n}\n\n<|marker_2|>fn b() {}<|marker_3|>\n<[fim-middle]>"), "{prompt}");
        assert!(prompt.ends_with("<[fim-middle]>"));
        assert_eq!(from, "use crate::price;\n\n".len());
        assert_eq!(to, "\n    합\n}\n\n".len());
    }

    #[test]
    fn zeta_answer_is_read_between_the_marks() {
        assert_eq!(Zeta::read("<|marker_1|>    let 합 = total(items);<|user_cursor|>\n<|marker_2|>"), "    let 합 = total(items);\n");
        assert_eq!(Zeta::read("<|marker_1|>a\nb\n"), "a\nb\n", "stopped at the closing mark, which the server leaves out");
        assert_eq!(Zeta::read("a\n<|marker_3|>junk"), "a\n");
    }

    #[test]
    fn zeta_rewrites_the_region_through_a_real_server() {
        let r = req();
        let (url, server) = super::super::tests::server(json!({"choices":[{"text":"<|marker_1|>fn a() {}\n\npub fn checkout(items: &[u32]) -> u32 {\n    let 합 = total(items);\n    합\n}\n\n"}]}).to_string(), 200);
        let z = Zeta { url: url.replace("/provider", "/v1/completions"), model: "zeta-2.1".into() };
        let reply = z.complete(&r, &CancelToken::default()).unwrap();
        let (from, to) = region(&r, ZETA_AROUND, ZETA_AROUND);
        assert_eq!(reply.kind, CompletionKind::Replace { back: r.prefix[from..].chars().count(), ahead: r.suffix[..to].chars().count() });
        assert!(reply.text.contains("let 합 = total(items);"));
        let body = server.join().unwrap();
        assert_eq!(body["model"], "zeta-2.1");
        assert_eq!(body["stop"][0], "<|marker_2|>");
        assert!(body["prompt"].as_str().unwrap().contains("<|user_cursor|>"));
        // The answer, as an insertion at the cursor: what the model added there.
        let old = format!("{}{}", &r.prefix[from..], &r.suffix[..to]);
        let at = r.prefix.len() - from;
        assert_eq!(super::super::inline::as_insert(&old, &reply.text, at).as_deref(), Some("al(items);"));
    }

    #[test]
    fn sweep_prompt_matches_the_measured_format() {
        let (prompt, _, _) = Sweep::prompt(&req());
        assert!(prompt.starts_with("<|file_sep|>src/price.rs\npub fn total(items: &[u32]) -> u32\n<|file_sep|>src/cart.rs.diff\noriginal:\npub fn checkout() {\nupdated:\npub fn checkout(items: &[u32]) -> u32 {\n<|file_sep|>original/src/cart.rs\nuse crate::price;"), "{prompt}");
        assert!(prompt.ends_with("fn b() {}\n<|file_sep|>updated/src/cart.rs"), "{prompt}");
        assert_eq!(Sweep::read("\n  a\n  b\n<|file_sep|>x"), "  a\n  b\n");
    }

    #[test]
    fn the_text_above_starts_at_a_line() {
        assert_eq!(tail("one\ntwo\nthree", 7), "three");
        assert_eq!(tail("한글\n둘", 100), "한글\n둘");
    }
}
