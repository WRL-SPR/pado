//! What in a turn's changed files deserves a second look: a secret written into code, a test
//! switched off or deleted, new dependencies, a change to what CI runs or to where packages come
//! from. Text only, so it is quick and needs no tools.
//!
//! The same look the old page takes in `src/agents/codecheck.ts`; the two are kept in step by
//! their tests, which use the same cases.
use crate::scoring::{Finding, Level};
use std::collections::HashSet;

/// One file a turn changed, as it was and as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changed {
    pub path: String,
    /// None: the file is new (or wasn't text).
    pub before: Option<String>,
    /// None: the file was deleted.
    pub after: Option<String>,
}

fn name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}
fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
/// `prefix` followed by at least `min` characters `ok` accepts; with `edge`, not in the middle of
/// a longer word.
fn token(line: &str, prefix: &str, ok: fn(char) -> bool, min: usize, edge: bool) -> bool {
    line.match_indices(prefix).any(|(at, _)| {
        let starts_word = !line[..at].chars().next_back().is_some_and(word);
        (!edge || starts_word) && line[at + prefix.len()..].chars().take_while(|c| ok(*c)).count() >= min
    })
}
/// A secret of a known shape on this line, by what it is.
fn known_secret(line: &str) -> Option<&'static str> {
    let upper = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
    let alnum = |c: char| c.is_ascii_alphanumeric();
    let dashed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if token(line, "AKIA", upper, 16, false) {
        return Some("AWS 액세스 키");
    }
    if ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"].iter().any(|p| token(line, p, alnum, 36, true)) || token(line, "github_pat_", word, 40, true) {
        return Some("GitHub 토큰");
    }
    if ["sk-ant-", "sk-proj-", "sk-"].iter().any(|p| token(line, p, dashed, 24, true)) {
        return Some("API 키");
    }
    if ["xoxa-", "xoxb-", "xoxp-", "xoxr-", "xoxs-"].iter().any(|p| token(line, p, |c| c.is_ascii_alphanumeric() || c == '-', 10, true)) {
        return Some("Slack 토큰");
    }
    if token(line, "AIza", dashed, 35, true) {
        return Some("Google API 키");
    }
    ["", "RSA ", "EC ", "OPENSSH ", "DSA "].iter().any(|kind| line.contains(&format!("-----BEGIN {kind}PRIVATE KEY-----"))).then_some("개인 키")
}

const ASSIGNED: &[&str] = &["api_key", "api-key", "apikey", "secret", "password", "passwd", "access_token", "access-token", "accesstoken", "auth_token", "auth-token", "authtoken"];
const PLACEHOLDER: &[&str] = &["your_", "your-", "example", "changeme", "dummy", "test", "sample", "placeholder"];

/// `password = "…"` and the like, with a value that isn't a placeholder or read from elsewhere:
/// the name it was given to.
fn assigned_secret(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    for key in ASSIGNED {
        for (at, _) in lower.match_indices(key) {
            let rest = &lower[at + key.len()..];
            if lower[..at].chars().next_back().is_some_and(word) || rest.chars().next().is_some_and(word) {
                continue;
            }
            // name, an optional closing quote, `:` or `=`, then a quoted value of some length.
            let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest).trim_start();
            let Some(rest) = rest.strip_prefix([':', '=']) else { continue };
            let Some(rest) = rest.trim_start().strip_prefix(['"', '\'']) else { continue };
            let value: String = rest.chars().take_while(|c| !matches!(c, '"' | '\'') && !c.is_whitespace()).collect();
            if value.chars().count() < 12 || !rest[value.len()..].starts_with(['"', '\'']) {
                continue;
            }
            let stands_in = value.starts_with(['x', '*']) || (value.starts_with('<') && value.contains('>')) || (value.starts_with("${") && value.contains('}')) || PLACEHOLDER.iter().any(|p| value.starts_with(p));
            if !stands_in {
                return Some(key);
            }
        }
    }
    None
}

/// Whether a path is a test by where it is or what it is called.
fn test_file(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    let file = name(&p);
    let in_folder = p.split('/').rev().skip(1).any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec"));
    let stem_says = file.rsplit_once('.').is_some_and(|(stem, ext)| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) && [".test", ".spec", "_test", "_spec", "-test", "-spec"].iter().any(|end| stem.ends_with(end)));
    in_folder || stem_says || (file.starts_with("test_") && file.ends_with(".py") && p.contains('/'))
}
/// A test switched off, or made the only one that runs.
fn skips(line: &str) -> bool {
    let called = |what: &str| line.match_indices(what).any(|(at, _)| !line[..at].chars().next_back().is_some_and(word));
    ["it", "test", "describe"].iter().any(|f| called(&format!("{f}.skip(")) || called(&format!("{f}.only(")))
        || ["xit(", "xdescribe(", "xtest(", "t.Skip("].iter().any(|f| called(f))
        || line.contains("@pytest.mark.skip")
        || line.contains("#[ignore]")
        || line.contains("[Ignore]")
        || line.match_indices("@Disabled").any(|(at, m)| !line[at + m.len()..].chars().next().is_some_and(word))
}

const LOCKFILES: &[&str] = &["package-lock.json", "pnpm-lock.yaml", "yarn.lock", "cargo.lock", "poetry.lock", "pipfile.lock", "go.sum", "composer.lock", "gemfile.lock", "bun.lockb"];

fn ci(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    let file = name(&p);
    format!("/{p}").contains("/.github/workflows/") || format!("/{p}").contains("/.circleci/") || matches!(file, ".gitlab-ci.yml" | "azure-pipelines.yml" | "azure-pipelines.yaml" | "jenkinsfile")
}
/// Where packages come from, and what the app itself is allowed.
fn settings(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    let file = name(&p);
    matches!(file, ".npmrc" | ".yarnrc" | ".yarnrc.yml" | ".pypirc" | "tauri.conf.json") || (file.ends_with(".json") && p.rsplit('/').nth(1) == Some("capabilities"))
}
fn env_file(path: &str) -> bool {
    let file = name(path).to_ascii_lowercase();
    file == ".env" || file.strip_prefix(".env.").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| word(c) || c == '-'))
}

/// Packages a package.json lists now that it didn't before.
fn new_packages(file: &Changed) -> Vec<String> {
    let deps = |text: &Option<String>| -> Vec<String> {
        let parsed: serde_json::Value = serde_json::from_str(text.as_deref().unwrap_or("{}")).unwrap_or_default();
        ["dependencies", "devDependencies"].iter().flat_map(|k| parsed[*k].as_object().into_iter().flat_map(|o| o.keys().cloned())).collect()
    };
    let was: HashSet<String> = deps(&file.before).into_iter().collect();
    let mut now = deps(&file.after);
    now.retain(|d| !was.contains(d));
    now.dedup();
    now
}

fn some(list: &[String]) -> String {
    if list.len() > 3 { format!("{} 외 {}개", list[..3].join(", "), list.len() - 3) } else { list.join(", ") }
}

/// What in a turn's changes deserves a second look. A secret is the one danger; the rest are
/// warnings a person reads on the item's report.
pub fn risk_signals(files: &[Changed]) -> Vec<Finding> {
    let mut out = vec![];
    let finding = |level: Level, rule: &str, text: String| Finding { level, rule: rule.into(), text };
    let (mut secrets, mut skipped) = (vec![], vec![]);
    for file in files {
        let Some(after) = &file.after else { continue };
        let old: HashSet<&str> = file.before.as_deref().unwrap_or("").lines().collect();
        // Lines that are in the file now and weren't before, by content: enough to look for patterns.
        for (i, line) in after.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !old.contains(l)) {
            if let Some(kind) = known_secret(line).or_else(|| assigned_secret(line)) {
                secrets.push(format!("{}:{} ({kind})", name(&file.path), i + 1));
            }
            if test_file(&file.path) && skips(line) {
                skipped.push(format!("{}:{}", name(&file.path), i + 1));
            }
        }
    }
    if !secrets.is_empty() {
        out.push(finding(Level::Danger, "secret", format!("비밀값처럼 보이는 글이 코드에 들어갔어요: {}", some(&secrets))));
    }
    let names = |keep: &dyn Fn(&Changed) -> bool| files.iter().filter(|f| keep(f)).map(|f| name(&f.path).to_string()).collect::<Vec<_>>();
    let removed = names(&|f| f.after.is_none() && f.before.is_some() && test_file(&f.path));
    if !removed.is_empty() {
        out.push(finding(Level::Warn, "test-removed", format!("테스트 파일을 지웠어요: {}", some(&removed))));
    }
    if !skipped.is_empty() {
        out.push(finding(Level::Warn, "test-skipped", format!("테스트를 건너뛰거나 하나만 돌게 했어요 (skip/only): {}", some(&skipped))));
    }
    let locks = names(&|f| LOCKFILES.contains(&name(&f.path).to_ascii_lowercase().as_str()));
    if !locks.is_empty() {
        out.push(finding(Level::Warn, "dependencies", format!("의존성 잠금 파일이 바뀌었어요: {}", some(&locks))));
    }
    let packages: Vec<String> = files.iter().filter(|f| name(&f.path).eq_ignore_ascii_case("package.json")).flat_map(new_packages).collect();
    if !packages.is_empty() {
        out.push(finding(Level::Warn, "new-package", format!("새 패키지를 들였어요: {}", some(&packages))));
    }
    let changed_ci = names(&|f| ci(&f.path));
    if !changed_ci.is_empty() {
        out.push(finding(Level::Warn, "ci", format!("CI 설정이 바뀌었어요: {}", some(&changed_ci))));
    }
    let changed_settings = names(&|f| settings(&f.path));
    if !changed_settings.is_empty() {
        out.push(finding(Level::Warn, "settings", format!("권한이나 패키지 출처 설정이 바뀌었어요: {}", some(&changed_settings))));
    }
    let env = names(&|f| env_file(&f.path) && f.after.is_some());
    if !env.is_empty() {
        out.push(finding(Level::Warn, "env-file", format!("환경 변수 파일을 만들거나 바꿨어요: {}", some(&env))));
    }
    out
}

/// Past this many cells the middle of a file is shown as one block rather than compared line by line.
const MAX_CELLS: usize = 1_000_000;
/// Lines of unchanged text shown around a change.
const CONTEXT: usize = 3;

/// The blocks that turn `a` into `b`: (where in `a`, how many lines of it, where in `b`, how many).
fn blocks(a: &[&str], b: &[&str]) -> Vec<(usize, usize, usize, usize)> {
    // Agents usually touch a few places; the shared start and end need no table.
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (n, m) = (a.len() - pre - suf, b.len() - pre - suf);
    if n == 0 && m == 0 {
        return vec![];
    }
    if n == 0 || m == 0 || n * m > MAX_CELLS {
        return vec![(pre, n, pre, m)];
    }
    // Longest common subsequence of the middle, read back into runs of differing lines.
    let w = m + 1;
    let mut lcs = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if a[pre + i] == b[pre + j] { lcs[(i + 1) * w + j + 1] + 1 } else { lcs[(i + 1) * w + j].max(lcs[i * w + j + 1]) };
        }
    }
    let mut out = vec![];
    let (mut i, mut j, mut si, mut sj) = (0, 0, 0, 0);
    while i < n || j < m {
        if i < n && j < m && a[pre + i] == b[pre + j] {
            if i > si || j > sj {
                out.push((pre + si, i - si, pre + sj, j - sj));
            }
            i += 1;
            j += 1;
            (si, sj) = (i, j);
        } else if j < m && (i >= n || lcs[i * w + j + 1] >= lcs[(i + 1) * w + j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    if i > si || j > sj {
        out.push((pre + si, i - si, pre + sj, j - sj));
    }
    out
}

/// A turn's changes as one diff a reviewer can read: each file's changed blocks with a few lines
/// around them, in the usual `-`/`+` form. Stops once it holds `limit` characters, saying how
/// many files were left out, so a huge change costs no more than a big one.
pub fn diff_text(files: &[Changed], limit: usize) -> String {
    let mut out = String::new();
    for (index, file) in files.iter().enumerate() {
        if out.len() >= limit {
            out.push_str(&format!("(변경이 커서 나머지 파일 {}개는 싣지 않았어요)\n", files.len() - index));
            break;
        }
        let path = file.path.replace('\\', "/");
        let a: Vec<&str> = file.before.as_deref().unwrap_or("").lines().collect();
        let b: Vec<&str> = file.after.as_deref().unwrap_or("").lines().collect();
        out.push_str(&match (&file.before, &file.after) {
            (None, _) => format!("--- /dev/null\n+++ b/{path}\n"),
            (_, None) => format!("--- a/{path}\n+++ /dev/null\n"),
            _ => format!("--- a/{path}\n+++ b/{path}\n"),
        });
        for (ai, n, bj, m) in blocks(&a, &b) {
            let (from, to) = (ai.saturating_sub(CONTEXT), (ai + n + CONTEXT).min(a.len()));
            out.push_str(&format!("@@ -{},{} +{},{} @@\n", from + 1, to - from, bj - (ai - from) + 1, (to - from) + m - n));
            for line in &a[from..ai] {
                out.push_str(&format!(" {line}\n"));
            }
            for line in &a[ai..ai + n] {
                out.push_str(&format!("-{line}\n"));
            }
            for line in &b[bj..bj + m] {
                out.push_str(&format!("+{line}\n"));
            }
            for line in &a[ai + n..to] {
                out.push_str(&format!(" {line}\n"));
            }
        }
    }
    out
}

/// What a reviewer's answer says, as findings: `[필수]` is something a person must see before
/// the item closes, `[권장]` a warning, `[참고]` a note. An answer with none of these found
/// nothing. Anything else the reviewer wrote is not acted on.
pub fn review_findings(reviewer: &str, answer: &str) -> Vec<Finding> {
    let who = if reviewer == "codex" { "Codex" } else { "Claude Code" };
    let rule = format!("review-{reviewer}");
    let found: Vec<Finding> = answer
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix(['-', '*']).unwrap_or(line).trim_start();
            let (level, rest) = [("[필수]", Level::Danger), ("[권장]", Level::Warn), ("[참고]", Level::Info)].into_iter().find_map(|(mark, level)| line.strip_prefix(mark).map(|rest| (level, rest.trim())))?;
            (!rest.is_empty()).then(|| Finding { level, rule: rule.clone(), text: format!("{who}: {}", rest.chars().take(300).collect::<String>()) })
        })
        .take(20)
        .collect();
    if found.is_empty() { vec![Finding { level: Level::Ok, rule, text: format!("{who} 검토: 문제를 찾지 못했어요") }] } else { found }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turns_changes_read_as_a_diff_and_a_reviewers_answer_as_findings() {
        let before = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";
        let after = "one\ntwo\nthree\nFOUR\nfive\nsix\nseven\neight\nnine\n";
        let diff = diff_text(&[file("src\\a.ts", Some(before), Some(after)), file("new.ts", None, Some("x\n")), file("gone.ts", Some("y\n"), None)], 10_000);
        assert!(diff.contains("--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,7 +1,7 @@\n one\n two\n three\n-four\n+FOUR\n five\n six\n seven\n"), "{diff}");
        assert!(diff.contains("+nine\n") && diff.contains("--- /dev/null\n+++ b/new.ts\n@@ -1,0 +1,1 @@\n+x\n") && diff.contains("+++ /dev/null\n@@ -1,1 +1,0 @@\n-y\n"), "{diff}");
        // The same text gives no blocks; a cut diff says what it left out.
        assert_eq!(diff_text(&[file("a.ts", Some("a\n"), Some("a\n"))], 100), "--- a/a.ts\n+++ b/a.ts\n");
        assert!(diff_text(&[file("a.ts", None, Some("a\n")), file("b.ts", None, Some("b\n"))], 10).contains("나머지 파일 1개"));

        let found = review_findings("codex", "생각해 보면\n- [필수] a.ts:4 — 빈 목록이면 터져요\n[권장] a.ts:9 — 이름\n  * [참고] 질문\n[필수]\n");
        assert_eq!(found.iter().map(|f| (f.level, f.rule.as_str())).collect::<Vec<_>>(), [(Level::Danger, "review-codex"), (Level::Warn, "review-codex"), (Level::Info, "review-codex")]);
        assert_eq!(found[0].text, "Codex: a.ts:4 — 빈 목록이면 터져요");
        let none = review_findings("claude", "[없음]");
        assert!(none.len() == 1 && none[0].level == Level::Ok && none[0].text.starts_with("Claude Code 검토"));
    }

    fn file(path: &str, before: Option<&str>, after: Option<&str>) -> Changed {
        Changed { path: path.into(), before: before.map(String::from), after: after.map(String::from) }
    }
    fn rules(files: &[Changed]) -> Vec<(Level, String)> {
        risk_signals(files).into_iter().map(|f| (f.level, f.rule)).collect()
    }

    #[test]
    fn a_secret_written_into_code_is_the_one_danger() {
        let key = format!("AKIA{}", "ABCDEFGHIJ123456");
        let token = format!("ghp_{}", "a".repeat(36));
        for line in [
            format!("const k = \"{key}\";"),
            format!("auth: {token}"),
            format!("x = \"sk-ant-{}\"", "b".repeat(30)),
            "-----BEGIN OPENSSH PRIVATE KEY-----".to_string(),
            "password = \"hunter2hunter2\"".to_string(),
            "\"api_key\": 'q8Zr3LmN0pWv7Yt2'".to_string(),
        ] {
            let found = risk_signals(&[file("src/config.ts", Some("a\n"), Some(&format!("a\n{line}\n")))]);
            assert!(found.len() == 1 && found[0].level == Level::Danger && found[0].rule == "secret" && found[0].text.contains("config.ts:2"), "{line}: {found:?}");
        }
        // Not secrets: a placeholder, a value read from elsewhere, a short value, a word that only holds the name.
        for line in [
            "password = \"your_password_here\"",
            "api_key = \"${API_KEY_FROM_ENV}\"",
            "secret = \"<put it here>\"",
            "password = \"short\"",
            "password = process.env.PASSWORD",
            "const secretary = \"Ms Kim of the office\"",
            "const task = \"ask-for-more-time-on-this-one-please\"",
        ] {
            assert!(risk_signals(&[file("src/config.ts", None, Some(line))]).is_empty(), "{line}");
        }
        // A secret that was already there is not this turn's doing.
        let old = format!("k = \"{key}\"\n");
        assert!(risk_signals(&[file("a.ts", Some(&old), Some(&format!("{old}// note\n")))]).is_empty());
    }

    #[test]
    fn tests_switched_off_or_deleted_are_said() {
        let found = rules(&[
            file("src/store.test.ts", Some("it(\"a\", f);\n"), Some("it.skip(\"a\", f);\ndescribe.only(\"b\", g);\n")),
            file("tests/old_test.py", Some("def test_x(): pass\n"), None),
            file("src/exit.ts", None, Some("exit.skip(1);\n")),
        ]);
        assert_eq!(found, [(Level::Warn, "test-removed".to_string()), (Level::Warn, "test-skipped".to_string())]);
        let text = &risk_signals(&[file("pkg/x_test.go", None, Some("func TestX(t *testing.T) {\n\tt.Skip(\"later\")\n}\n"))])[0].text;
        assert!(text.contains("x_test.go:2"));
        // The same call outside a test file is not a skipped test.
        assert!(risk_signals(&[file("src/runner.ts", None, Some("it.skip(\"a\", f);\n"))]).is_empty());
        for path in ["src/a.test.ts", "web/a.spec.tsx", "tests/a.py", "pkg/a_test.go", "x/test_a.py", "src/__tests__/a.js"] {
            assert!(test_file(path), "{path}");
        }
        for path in ["src/contest.ts", "src/latest/a.ts", "test_a.py", "src/attest.rs"] {
            assert!(!test_file(path), "{path}");
        }
    }

    #[test]
    fn dependencies_ci_and_settings_are_said() {
        let found = rules(&[
            file("package-lock.json", Some("{}"), Some("{ }")),
            file("package.json", Some(r#"{"dependencies":{"a":"1"}}"#), Some(r#"{"dependencies":{"a":"1","left-pad":"1"},"devDependencies":{"vitest":"1"}}"#)),
            file(".github/workflows/ci.yml", Some("a"), Some("b")),
            file("src-tauri/capabilities/default.json", Some("{}"), Some("{ }")),
            file(".npmrc", None, Some("registry=https://example.test\n")),
            file(".env.local", None, Some("A=1\n")),
            file("src/environment.ts", None, Some("export {};\n")),
        ]);
        assert_eq!(found.iter().map(|(_, rule)| rule.as_str()).collect::<Vec<_>>(), ["dependencies", "new-package", "ci", "settings", "env-file"]);
        assert!(found.iter().all(|(level, _)| *level == Level::Warn));
        let packages = &risk_signals(&[file("web/package.json", None, Some(r#"{"dependencies":{"a":"1","b":"1","c":"1","d":"1"}}"#))])[0].text;
        assert!(packages.contains("a, b, c 외 1개"));
        // An ordinary change says nothing.
        assert!(risk_signals(&[file("src/store.ts", Some("a\n"), Some("b\n"))]).is_empty());
    }
}
