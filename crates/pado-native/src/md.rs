//! What an agent says, read as the little Markdown agents write: paragraphs, headings, list
//! items and fenced code. Enough to show an answer without its marks; not a Markdown renderer.
//! Links show their text, emphasis marks and backticks are dropped, and anything not understood
//! stays as it was written.

/// One piece of an answer, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Lines that belong together.
    Text(String),
    Heading(String),
    /// A list item, without its mark.
    Item(String),
    /// A fenced block as written, and the language named after the fence.
    Code(String, String),
}

/// The most blocks one answer is split into; what is left goes into the last one as text.
pub const MAX_BLOCKS: usize = 200;

/// `[text](address)` shows as its text (the address when there is no text); `**`, `__` and
/// backticks are dropped. A lone `*` or `_` is left alone: it is as likely to be code.
pub fn inline(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let found = after.find("](").and_then(|close| after[close + 2..].find(')').map(|end| (close, close + 2 + end)));
        match found {
            // A link's text holds no line break or bracket of its own.
            Some((close, end)) if !after[..close].contains(['[', '\n']) && !after[close + 2..end].contains([' ', '\n']) => {
                out.push_str(&rest[..open]);
                let (text, address) = (after[..close].trim(), &after[close + 2..end]);
                out.push_str(if text.is_empty() { address } else { text });
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

/// A list item's text when the line is one: `- x`, `* x`, `+ x`, `1. x`.
fn item(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|mark| t.strip_prefix(mark)) {
        return Some(rest);
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    (1..=3).contains(&digits).then(|| t[digits..].strip_prefix(". ")).flatten()
}

pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    let mut para: Vec<String> = vec![];
    let mut code: Option<(String, Vec<&str>)> = None;
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Text(para.join("\n")));
            para.clear();
        }
    };
    let mut lines = text.lines();
    for line in lines.by_ref() {
        if out.len() >= MAX_BLOCKS {
            para.push(line.to_string());
            continue;
        }
        let trimmed = line.trim_start();
        if let Some((lang, body)) = code.as_mut() {
            if trimmed.starts_with("```") {
                out.push(Block::Code(body.join("\n"), std::mem::take(lang)));
                code = None;
            } else {
                body.push(line);
            }
            continue;
        }
        if let Some(lang) = trimmed.strip_prefix("```") {
            flush(&mut para, &mut out);
            code = Some((lang.trim().chars().take(20).collect(), vec![]));
        } else if trimmed.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some(title) = trimmed.strip_prefix('#').map(|t| t.trim_start_matches('#')).filter(|t| t.starts_with(' ')) {
            flush(&mut para, &mut out);
            out.push(Block::Heading(inline(title.trim())));
        } else if let Some(said) = item(line) {
            flush(&mut para, &mut out);
            out.push(Block::Item(inline(said.trim())));
        } else {
            para.push(inline(line));
        }
    }
    flush(&mut para, &mut out);
    // A fence still open (the answer is still coming, or was cut): shown as code so far.
    if let Some((lang, body)) = code {
        out.push(Block::Code(body.join("\n"), lang));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_as_paragraphs_headings_items_and_code() {
        let said = "Added `quarter` to [math.ts](file:///C:/x/src/math.ts#L6-L8):\nsecond line\n\n```ts\nexport function quarter(n: number) {\n  return n / 4; // **not** `touched`\n}\n```\n\n## What changed\n- one **file**\n2. tests *not* run\nsnake_case and a * b stay";
        assert_eq!(blocks(said), [
            Block::Text("Added quarter to math.ts:\nsecond line".into()),
            Block::Code("export function quarter(n: number) {\n  return n / 4; // **not** `touched`\n}".into(), "ts".into()),
            Block::Heading("What changed".into()),
            Block::Item("one file".into()),
            Block::Item("tests *not* run".into()),
            Block::Text("snake_case and a * b stay".into()),
        ]);
        // Still coming: the open fence is code so far. Nothing said is nothing.
        assert_eq!(blocks("so:\n```\nlet a = 1;"), [Block::Text("so:".into()), Block::Code("let a = 1;".into(), String::new())]);
        assert!(blocks("").is_empty() && blocks("\n\n").is_empty());
        // What isn't a link stays as written; a link with no text shows its address.
        assert_eq!(inline("a[0] = b[1](x y) and [](https://a.test/p) and [t](u)"), "a[0] = b[1](x y) and https://a.test/p and t");
        assert_eq!(inline("#hashtag is text"), "#hashtag is text");
        assert_eq!(blocks("#hashtag is text"), [Block::Text("#hashtag is text".into())]);
        // A very long answer stops being split, and none of it is lost.
        let many: String = (0..MAX_BLOCKS + 5).map(|i| format!("- item {i}\n")).collect();
        let split = blocks(&many);
        assert_eq!(split.len(), MAX_BLOCKS + 1);
        assert!(matches!(split.last(), Some(Block::Text(rest)) if rest.contains("item 204")));
    }
}
