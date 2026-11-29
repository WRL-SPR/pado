//! The range a change may touch (`--scope`): files and folders, by path or by glob. A change
//! outside it is what the board holds for a person when an item's worker went past the files it
//! was given (`rules::hold_outside`), and what the bench's "with a range" condition measures.

/// The paths and globs given, each as the user wrote it and as it is matched.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub given: Vec<String>,
}

/// A path as it is compared: `/` between parts, no `./` before or `/` after, and in lower case,
/// as the board compares an item's range (`rules::norm`).
fn norm(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).trim_end_matches('/').to_lowercase()
}

/// Whether `path` matches `glob`, part by part: `**` is any number of parts (none too), `*` any
/// run of characters within a part, `?` one character.
fn glob(glob: &[&str], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| self::glob(rest, &path[skip..])),
        Some((part, rest)) => path.split_first().is_some_and(|(first, after)| one(part.as_bytes(), first.as_bytes()) && self::glob(rest, after)),
    }
}

/// One part of a path against one part of a glob.
fn one(glob: &[u8], text: &[u8]) -> bool {
    match glob.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|skip| one(rest, &text[skip..])),
        // `?` takes one character, which may be more than one byte.
        Some((b'?', rest)) => {
            let width = text.first().map_or(0, |b| if *b < 0x80 { 1 } else { (b.leading_ones() as usize).max(1) });
            width > 0 && width <= text.len() && one(rest, &text[width..])
        }
        Some((c, rest)) => text.first() == Some(c) && one(rest, &text[1..]),
    }
}

impl Scope {
    /// The range from `--scope`, its entries given one by one or apart by commas.
    pub fn new(given: &[String]) -> Result<Scope, String> {
        let given: Vec<String> = given.iter().map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
        for g in &given {
            if g.starts_with('/') || g.as_bytes().get(1) == Some(&b':') || norm(g).split('/').any(|part| part == "..") {
                return Err(format!("범위는 폴더 안의 상대 경로로 적어 주세요: {g}"));
            }
        }
        Ok(Scope { given })
    }

    pub fn is_empty(&self) -> bool {
        self.given.is_empty()
    }

    /// Whether the range holds `path`: a glob it matches, or a path that is it or holds it.
    pub fn holds(&self, path: &str) -> bool {
        let path = norm(path);
        let parts: Vec<&str> = path.split('/').collect();
        self.given.iter().map(|g| norm(g)).any(|g| {
            if g.contains(['*', '?']) {
                glob(&g.split('/').collect::<Vec<_>>(), &parts)
            } else {
                g.is_empty() || path == g || path.starts_with(&format!("{g}/"))
            }
        })
    }

    /// The paths of `files` outside the range; none when there is no range.
    pub fn outside<'a>(&self, files: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        if self.is_empty() {
            return vec![];
        }
        files.into_iter().filter(|f| !self.holds(f)).collect()
    }

    /// The line the reviewer reads, in the words of the board's requirement (`rules::requirement`).
    pub fn requirement_line(&self) -> String {
        format!("- 건드릴 범위: {} (이 밖의 파일은 바꾸면 안 돼요)", self.given.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(given: &[&str]) -> Scope {
        Scope::new(&given.iter().map(|g| g.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn a_range_holds_its_files_its_folders_and_what_its_globs_match() {
        let s = scope(&["src/stats.py", "tests/", "docs/**/*.md", "*.toml", "lib/?.rs"]);
        for inside in ["src/stats.py", "SRC\\Stats.py", "tests/test_a.py", "tests/deep/x.py", "docs/a.md", "docs/x/y/b.md", "Cargo.toml", "lib/a.rs"] {
            assert!(s.holds(inside), "{inside}");
        }
        for outside in ["src/other.py", "src/stats.pyc", "testsuite/a.py", "docs/a.txt", "sub/Cargo.toml", "lib/ab.rs", "README.md"] {
            assert!(!s.holds(outside), "{outside}");
        }
        assert_eq!(s.outside(["src/stats.py", "README.md", "a/b.toml"]), ["README.md", "a/b.toml"]);
        // `**` alone is everything; a part's glob doesn't reach past a `/`.
        assert!(scope(&["**"]).holds("a/b/c"));
        assert!(!scope(&["src/*"]).holds("src/a/b.rs") && scope(&["src/*"]).holds("src/a.rs") && scope(&["src/**"]).holds("src/a/b.rs"));
        assert!(scope(&["한글/?.md"]).holds("한글/가.md"));
        // No range, nothing outside it.
        assert!(Scope::default().outside(["a"]).is_empty());
    }

    #[test]
    fn a_range_is_written_inside_the_folder() {
        for bad in ["/etc", "C:\\work", "../x", "src/../../y"] {
            assert!(Scope::new(&[bad.to_string()]).is_err(), "{bad}");
        }
        assert_eq!(scope(&[" a ", ""]).given, ["a"]);
        assert_eq!(scope(&["src", "tests"]).requirement_line(), "- 건드릴 범위: src, tests (이 밖의 파일은 바꾸면 안 돼요)");
    }
}
