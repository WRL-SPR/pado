//! Small rules of typing code: what Enter puts on the new line, and which bracket goes with the
//! one at the cursor. Positions are in chars, like the buffer's.
use ropey::Rope;

/// How far [`matching_bracket`] looks for the other bracket, so a huge file costs little.
pub const BRACKET_REACH: usize = 200_000;

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// The leading spaces and tabs of a line.
pub fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// What Enter inserts with the cursor between `before` and `after` (the rest of its line on each
/// side), and where the cursor goes in it, in chars. The new line keeps the line's indentation;
/// after an opening bracket (or a `:` ending a Python block header) it goes in one `unit`
/// further, and when the closing bracket follows right away, that bracket moves to a line of its
/// own back at the line's indentation.
pub fn enter(before: &str, after: &str, unit: &str, newline: &str, python: bool) -> (String, usize) {
    let indent = indent_of(before);
    let last = before.trim_end().chars().last();
    let opens = last.is_some_and(|c| PAIRS.iter().any(|(o, _)| *o == c)) || (python && last == Some(':'));
    if !opens {
        let text = format!("{newline}{indent}");
        let at = text.chars().count();
        return (text, at);
    }
    let inner = format!("{newline}{indent}{unit}");
    let at = inner.chars().count();
    let closes = last.and_then(|o| PAIRS.iter().find(|(open, _)| *open == o)).is_some_and(|(_, close)| after.trim_start().starts_with(*close));
    if closes {
        (format!("{inner}{newline}{indent}"), at)
    } else {
        (inner, at)
    }
}

/// The bracket that goes with the one at `at` (or, when there is none there, the one just before
/// it), as the pair (this one, its match). Counts nesting; doesn't know about strings or
/// comments. None when neither side of the cursor is a bracket, or the match is past
/// [`BRACKET_REACH`].
pub fn matching_bracket(text: &Rope, at: usize) -> Option<(usize, usize)> {
    let len = text.len_chars();
    let is_bracket = |i: usize| i < len && PAIRS.iter().any(|(o, c)| *o == text.char(i) || *c == text.char(i));
    let here = if is_bracket(at) { at } else if at > 0 && is_bracket(at - 1) { at - 1 } else { return None };
    let c = text.char(here);
    let (open, close, forward) = PAIRS.iter().find_map(|&(o, cl)| if c == o { Some((o, cl, true)) } else if c == cl { Some((o, cl, false)) } else { None })?;
    let mut depth = 0usize;
    if forward {
        for (n, i) in (here + 1..len).enumerate() {
            if n > BRACKET_REACH {
                return None;
            }
            match text.char(i) {
                ch if ch == open => depth += 1,
                ch if ch == close && depth == 0 => return Some((here, i)),
                ch if ch == close => depth -= 1,
                _ => {}
            }
        }
    } else {
        for (n, i) in (0..here).rev().enumerate() {
            if n > BRACKET_REACH {
                return None;
            }
            match text.char(i) {
                ch if ch == close => depth += 1,
                ch if ch == open && depth == 0 => return Some((here, i)),
                ch if ch == open => depth -= 1,
                _ => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_keeps_and_deepens_the_indentation() {
        // A plain line: the same indentation.
        assert_eq!(enter("    let a = 1;", "", "    ", "\n", false), ("\n    ".to_string(), 5));
        // After an opening bracket: one step in.
        assert_eq!(enter("fn main() {", "", "    ", "\n", false), ("\n    ".to_string(), 5));
        // Between a pair: the closing one goes to its own line, the cursor in between.
        assert_eq!(enter("\tif x {", "}", "\t", "\r\n", false), ("\r\n\t\t\r\n\t".to_string(), 4));
        assert_eq!(enter("call(", " )", "  ", "\n", false), ("\n  \n".to_string(), 3));
        // Python's block header, only in Python.
        assert_eq!(enter("def f():", "", "    ", "\n", true), ("\n    ".to_string(), 5));
        assert_eq!(enter("a = {1: 2}", "", "    ", "\n", true), ("\n".to_string(), 1));
        assert_eq!(enter("label:", "", "    ", "\n", false), ("\n".to_string(), 1));
        // Korean text before the cursor counts in chars.
        assert_eq!(enter("  // 한글 {", "", "  ", "\n", false).1, 5);
    }

    #[test]
    fn a_bracket_finds_its_partner_across_nesting() {
        let text = Rope::from_str("f(a[1], {b: (2)}) x");
        // At the first `(`: its `)` is the one after `}`.
        assert_eq!(matching_bracket(&text, 1), Some((1, 16)));
        // Just after the closing one, it is found going back.
        assert_eq!(matching_bracket(&text, 17), Some((16, 1)));
        assert_eq!(matching_bracket(&text, 8), Some((8, 15)));
        // Not by a bracket, or one without a partner.
        assert_eq!(matching_bracket(&text, 19), None);
        assert_eq!(matching_bracket(&Rope::from_str("(()"), 0), None);
        assert_eq!(matching_bracket(&Rope::from_str(""), 0), None);
    }
}
