//! Turning the lines the cursors are on into line comments and back (Ctrl+/), as editors do:
//! when every line that has text already starts with the comment mark it is taken off, else
//! the mark goes in at the shallowest indentation of those lines. Blank lines are left alone.
use crate::cursors::{blocks, line_len, Outcome, Sel};
use ropey::Rope;
use std::ops::Range;

/// What starts a line comment in a file with this extension (without the dot, any case). None
/// for a language that has none (HTML, CSS, Markdown, JSON) or one not known here.
pub fn line_comment(ext: &str) -> Option<&'static str> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" | "go" | "java" | "cs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "kt" | "kts" | "swift" | "php" | "scala" | "dart" | "zig" | "proto" | "jsonc" | "groovy" | "gradle" | "fs" | "fsx" | "v" | "sv" => "//",
        "py" | "pyi" | "rb" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "yaml" | "yml" | "toml" | "r" | "pl" | "pm" | "ex" | "exs" | "nim" | "cmake" | "dockerfile" | "makefile" | "mk" | "conf" | "ini" | "env" | "gitignore" | "tf" | "jl" | "cr" | "nix" => "#",
        "sql" | "lua" | "hs" | "elm" | "ada" => "--",
        "lisp" | "clj" | "cljs" | "el" | "scm" | "rkt" | "asm" | "s" => ";",
        "bat" | "cmd" => "REM",
        "tex" | "erl" | "m" => "%",
        "vim" => "\"",
        _ => return None,
    })
}

/// The comment mark for a file by its name: the extension, or for a file with none (or a dot
/// file such as `.gitignore`) the name itself.
pub fn line_comment_for(name: &str) -> Option<&'static str> {
    // A file known by its whole name (`Dockerfile.dev`, `.env.local`, `tsconfig.json`) by what it is.
    match pado_index::grammar::language_id(name) {
        Some("dockerfile" | "makefile" | "cmake" | "ignore" | "dotenv" | "shellscript") => return Some("#"),
        Some("jsonc") => return Some("//"),
        _ => {}
    }
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => line_comment(ext),
        Some((_, rest)) => line_comment(rest),
        None => line_comment(name),
    }
}

/// Comments out, or back in, every line the selections touch. One call is one edit, so one undo
/// takes it back. The cursors stay on the same text.
pub fn toggle(text: &Rope, sels: &[Sel], mark: &str) -> Outcome {
    let lines: Vec<usize> = blocks(text, sels).into_iter().flat_map(|(a, b)| a..=b).filter(|&l| !line_str(text, l).trim().is_empty()).collect();
    if lines.is_empty() {
        return (vec![], sels.to_vec());
    }
    let indent = |l: usize| line_str(text, l).chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let commented = lines.iter().all(|&l| line_str(text, l).trim_start().starts_with(mark));
    let mark_len = mark.chars().count();
    let edits: Vec<(Range<usize>, String)> = if commented {
        lines
            .iter()
            .map(|&l| {
                let s = line_str(text, l);
                let at = text.line_to_char(l) + indent(l);
                // The space after the mark goes too, when there is one.
                let spaced = s.chars().nth(indent(l) + mark_len) == Some(' ');
                (at..at + mark_len + spaced as usize, String::new())
            })
            .collect()
    } else {
        let col = lines.iter().map(|&l| indent(l)).min().unwrap_or(0);
        lines.iter().map(|&l| (text.line_to_char(l) + col..text.line_to_char(l) + col, format!("{mark} "))).collect()
    };
    let moved = sels.iter().map(|s| Sel { anchor: through(&edits, s.anchor), head: through(&edits, s.head) }).collect();
    (edits, moved)
}

fn line_str(text: &Rope, line: usize) -> String {
    text.line(line).chars().take(line_len(text, line)).collect()
}

/// Where `at` is once `edits` (in order, counted in the text as it was) are made. A spot an edit
/// takes away goes to where that edit starts; one at an insertion goes after it.
fn through(edits: &[(Range<usize>, String)], at: usize) -> usize {
    let mut by: isize = 0;
    for (range, new) in edits {
        let new_len = new.chars().count() as isize;
        if range.end <= at {
            by += new_len - range.len() as isize;
        } else if range.start < at {
            return (range.start as isize + by) as usize;
        }
    }
    (at as isize + by) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    fn run(text: &str, at: Vec<Sel>, mark: &str) -> (String, Vec<Sel>) {
        let mut buffer = Buffer::from_text(text);
        let (edits, sels) = toggle(buffer.text(), &at, mark);
        buffer.edit_many(&edits);
        (buffer.text().to_string(), sels)
    }

    #[test]
    fn lines_are_commented_at_the_shallowest_indentation_and_back() {
        let text = "fn a() {\n    let x = 1;\n\n        y();\n}\n";
        // Lines 2 to 4: the blank one is left alone.
        let all = vec![Sel { anchor: 9, head: 30 }];
        let (done, _) = run(text, all.clone(), "//");
        assert_eq!(done, "fn a() {\n    // let x = 1;\n\n    //     y();\n}\n");
        let (back, _) = run(&done, vec![Sel { anchor: 9, head: 36 }], "//");
        assert_eq!(back, text);
    }

    #[test]
    fn a_mix_of_commented_and_plain_lines_is_all_commented() {
        let (done, _) = run("# a\nb\n", vec![Sel { anchor: 0, head: 5 }], "#");
        assert_eq!(done, "# # a\n# b\n");
        // A mark with no space after it comes off alone; of several spaces only one goes.
        let (back, _) = run("#a\n#  b\n", vec![Sel { anchor: 0, head: 5 }], "#");
        assert_eq!(back, "a\n b\n");
    }

    #[test]
    fn cursors_stay_on_their_text() {
        let (done, sels) = run("ab\ncd", vec![Sel::caret(1), Sel::caret(4)], "//");
        assert_eq!(done, "// ab\n// cd");
        assert_eq!(sels, [Sel::caret(4), Sel::caret(10)]);
        let (_, sels) = run(&done, sels, "//");
        assert_eq!(sels, [Sel::caret(1), Sel::caret(4)]);
        // A cursor inside the mark that goes ends up where it was.
        let (_, sels) = run("// x", vec![Sel::caret(1)], "//");
        assert_eq!(sels, [Sel::caret(0)]);
        // Only blank lines: nothing changes.
        let (done, _) = run("\n  \n", vec![Sel { anchor: 0, head: 3 }], "//");
        assert_eq!(done, "\n  \n");
    }

    #[test]
    fn the_mark_comes_from_the_file_name() {
        assert_eq!(line_comment_for("src/main.rs"), Some("//"));
        assert_eq!(line_comment_for("C:\\x\\a.PY"), Some("#"));
        assert_eq!(line_comment_for("Dockerfile"), Some("#"));
        assert_eq!(line_comment_for(".gitignore"), Some("#"));
        assert_eq!(line_comment_for("q.sql"), Some("--"));
        assert_eq!(line_comment_for("index.html"), None);
        assert_eq!(line_comment_for("README.md"), None);
        assert_eq!(line_comment_for("deploy/Dockerfile.dev"), Some("#"));
        assert_eq!(line_comment_for(".env.local"), Some("#"));
        assert_eq!(line_comment_for("tsconfig.json"), Some("//"));
        assert_eq!(line_comment_for("package.json"), None);
    }
}
