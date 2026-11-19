//! When an inline suggestion is worth asking for, and how much of one is taken: requests are
//! saved where a suggestion is rarely wanted (inside a comment or a string, while typing fast),
//! one that is being typed out goes on without a new request, and it can be taken a word or a
//! line at a time.
use std::time::Duration;

/// Whether the cursor, at the end of `before` (its line up to it), is inside a comment or a
/// string, by the file's extension. A line-by-line look: a block comment's inner lines are known
/// by their leading `*`.
pub fn quiet_here(before: &str, ext: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    let hash = matches!(ext.as_str(), "py" | "pyi" | "rb" | "sh" | "bash" | "zsh" | "ps1" | "toml" | "yaml" | "yml" | "r" | "pl" | "conf" | "ini");
    let dash = matches!(ext.as_str(), "sql" | "lua" | "hs");
    let slash = !hash || ext == "ps1";
    // A Rust or OCaml `'` is often a lifetime, not the start of a string.
    let single = !matches!(ext.as_str(), "rs" | "ml");
    let trimmed = before.trim_start();
    if slash && (trimmed.starts_with("* ") || trimmed == "*" || trimmed.starts_with("/*") && !trimmed.contains("*/")) {
        return true;
    }
    let mut quote: Option<char> = None;
    let mut chars = before.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '`' => quote = Some(c),
                '\'' if single => quote = Some(c),
                '/' if slash && chars.peek() == Some(&'/') => return true,
                '/' if slash && chars.peek() == Some(&'*') => {
                    chars.next();
                    // A block comment closed on the same line is passed.
                    let mut last = ' ';
                    let mut closed = false;
                    for c in chars.by_ref() {
                        if last == '*' && c == '/' {
                            closed = true;
                            break;
                        }
                        last = c;
                    }
                    if !closed {
                        return true;
                    }
                }
                '#' if hash => return true,
                '-' if dash && chars.peek() == Some(&'-') => return true,
                _ => {}
            },
        }
    }
    quote.is_some()
}

/// How long typing must pause before a suggestion is asked for. Fast typing (the last few keys
/// each within 120 ms of the one before) waits longer: whoever types like that knows what comes.
/// `gaps`: the times between the last keys, newest last.
pub fn pause_for(gaps: &[Duration]) -> Duration {
    let fast = gaps.len() >= 4 && gaps[gaps.len() - 4..].iter().all(|g| *g < Duration::from_millis(120));
    Duration::from_millis(if fast { 700 } else { 350 })
}

/// What is left of a suggestion once `typed` was typed at its start: the rest, without asking
/// again. None when what was typed is not what it said.
pub fn continued(suggestion: &str, typed: &str) -> Option<String> {
    let typed = typed.replace("\r\n", "\n");
    let rest = suggestion.strip_prefix(typed.as_str())?;
    (!typed.is_empty() && !rest.is_empty()).then(|| rest.to_string())
}

/// How much of a suggestion one word is (in bytes): the spaces before it and the word, or a run
/// of signs. Letters of any script count as a word's, so 한글 goes as one.
pub fn next_word(text: &str) -> usize {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut chars = text.char_indices().peekable();
    // Spaces first (not a line break: that is the next line's to take).
    while let Some((_, c)) = chars.peek() {
        if *c == ' ' || *c == '\t' {
            chars.next();
        } else {
            break;
        }
    }
    let Some(&(start, first)) = chars.peek() else { return text.len() };
    if first == '\r' || first == '\n' {
        let len = if text[start..].starts_with("\r\n") { 2 } else { 1 };
        return start + len;
    }
    let same = |c: char| if word(first) { word(c) } else { !word(c) && !c.is_whitespace() };
    text[start..].char_indices().find(|(_, c)| !same(*c)).map_or(text.len(), |(at, _)| start + at)
}

/// How much of a suggestion its first line is (in bytes), with the line break, so what is left
/// starts on the next line.
pub fn next_line(text: &str) -> usize {
    match text.find('\n') {
        Some(at) => at + 1,
        None => text.len(),
    }
}

/// Takes the first `bytes` of a suggestion: what goes into the file (its line breaks as the file
/// has them), how many characters that is there (where the cursor ends up), and what is left to
/// show after it.
pub fn take(suggestion: &str, bytes: usize, crlf: bool) -> (String, usize, String) {
    let mut cut = bytes.min(suggestion.len());
    while !suggestion.is_char_boundary(cut) {
        cut += 1;
    }
    let taken = &suggestion[..cut];
    let typed = if crlf { taken.replace("\r\n", "\n").replace('\n', "\r\n") } else { taken.to_string() };
    let chars = typed.chars().count();
    (typed, chars, suggestion[cut..].to_string())
}

/// A rewrite of the lines around the cursor that only adds text at the cursor, as that text:
/// shown and taken like any completion. `at`: where the cursor is in `old`, in bytes.
pub fn as_insert(old: &str, new: &str, at: usize) -> Option<String> {
    let (before, after) = old.split_at(at);
    if new.len() < old.len() {
        return None;
    }
    let middle = new.strip_prefix(before)?.strip_suffix(after)?;
    (!middle.is_empty()).then(|| middle.to_string())
}

/// The first line a rewrite changes, counted from the region's first line: where the jump goes.
pub fn first_changed_line(old: &str, new: &str) -> usize {
    old.lines().zip(new.lines()).take_while(|(a, b)| a == b).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_strings_are_quiet() {
        for (before, ext) in [("    // 설명을 쓰는 중", "rs"), ("let s = \"반쯤 쓴 문자", "rs"), ("  # note", "py"), ("x = 'abc", "py"), ("  * inside a block", "ts"), ("/* open", "c"), ("select 1 -- why", "sql"), ("const t = `tmpl ${", "js")] {
            assert!(quiet_here(before, ext), "{before}");
        }
        for (before, ext) in [("let x = foo(", "rs"), ("fn f<'a>(x: &'a str) -> ", "rs"), ("let s = \"done\"; let y = ", "rs"), ("a = 1 / 2", "py"), ("x = \"a\\\"b\" + ", "ts"), ("/* closed */ let a = ", "rs"), ("let 한글 = ", "rs"), ("x = a - b", "sql")] {
            assert!(!quiet_here(before, ext), "{before}");
        }
    }

    #[test]
    fn fast_typing_waits_longer() {
        let ms = Duration::from_millis;
        assert_eq!(pause_for(&[]), ms(350));
        assert_eq!(pause_for(&[ms(80), ms(90), ms(70), ms(100)]), ms(700));
        assert_eq!(pause_for(&[ms(80), ms(90), ms(300), ms(100)]), ms(350));
    }

    #[test]
    fn typing_what_the_suggestion_says_keeps_the_rest() {
        assert_eq!(continued("total(items)", "to").as_deref(), Some("tal(items)"));
        assert_eq!(continued("합계(값)", "합").as_deref(), Some("계(값)"));
        assert_eq!(continued("a\nb", "a\r\n").as_deref(), Some("b"), "Enter in a CRLF file is the suggestion's line break");
        assert_eq!(continued("total", "x"), None);
        assert_eq!(continued("total", "total"), None, "nothing left");
    }

    #[test]
    fn a_word_and_a_line_at_a_time() {
        let s = "  let 합계 = items.iter();\n  합계";
        assert_eq!(&s[..next_word(s)], "  let");
        let rest = &s[next_word(s)..];
        assert_eq!(&rest[..next_word(rest)], " 합계");
        let rest = &rest[next_word(rest)..];
        assert_eq!(&rest[..next_word(rest)], " =");
        assert_eq!(&s[..next_line(s)], "  let 합계 = items.iter();\n");
        assert_eq!(&s[next_line(s)..], "  합계");
        assert_eq!(next_line("끝"), "끝".len());
        // At a line break the word is the break.
        assert_eq!(next_word("\nx"), 1);
        assert_eq!(next_word("\r\nx"), 2);
        assert_eq!(next_word("😀😀 x"), "😀😀".len(), "signs go together, whatever their width in UTF-16");
        assert_eq!(next_word(""), 0);
    }

    #[test]
    fn what_is_taken_goes_in_as_the_file_writes_it() {
        // Hangul and an emoji (two UTF-16 units, four bytes, one character in the editor).
        let s = "합계😀 + 1\n    다음 줄";
        let (typed, chars, rest) = take(s, next_word(s), false);
        assert_eq!((typed.as_str(), chars, rest.as_str()), ("합계", 2, "😀 + 1\n    다음 줄"));
        let (typed, chars, rest) = take(&rest, next_word(&rest), false);
        assert_eq!((typed.as_str(), chars, typed.encode_utf16().count()), ("😀", 1, 2));
        // A line taken in a CRLF file goes in with CRLF; the cursor moves by the characters there
        // (the editor's text counts `\r` and `\n` as one each).
        let (typed, chars, rest) = take(&rest, next_line(&rest), true);
        assert_eq!((typed.as_str(), chars, rest.as_str()), (" + 1\r\n", 6, "    다음 줄"));
        // A cut inside a character moves to its end.
        assert_eq!(take("한글", 1, false).0, "한");
        assert_eq!(take("ab", 9, false), ("ab".to_string(), 2, String::new()));
    }

    #[test]
    fn a_rewrite_that_only_adds_at_the_cursor_is_an_insertion() {
        assert_eq!(as_insert("let a = to\n}\n", "let a = total;\n}\n", 10).as_deref(), Some("tal;"));
        assert_eq!(as_insert("a\nb\n", "a\nX\n", 2), None, "a change elsewhere is a rewrite");
        assert_eq!(as_insert("ab", "ab", 1), None);
        assert_eq!(first_changed_line("a\nb\nc", "a\nb\nC"), 2);
    }
}
