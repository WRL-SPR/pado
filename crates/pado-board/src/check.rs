//! What in a turn's changed files deserves a second look: a secret written into code, a test
//! switched off, weakened or deleted, code that deletes a whole home folder or drive, new
//! dependencies, a change to what CI runs or to where packages come from. Text only, so it is
//! quick and needs no tools.
//!
//! The tests' rules count, so that tidying them is not taken for weakening them: more skips than
//! the file had, fewer checks over all the tests than before (a test moved to another file loses
//! none), a comparison traded for a looser look, or a check that can't fail.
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
/// A line that only talks about code: a comment. `#[` is Rust's attribute, not a comment.
fn comment(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("//") || t.starts_with("/*") || t.starts_with("* ") || (t.starts_with('#') && !t.starts_with("#["))
}
/// A test switched off, marked as expected to fail, or made the only one that runs.
fn skips(line: &str) -> bool {
    if comment(line) {
        return false;
    }
    let called = |what: &str| line.match_indices(what).any(|(at, _)| !line[..at].chars().next_back().is_some_and(word));
    ["it", "test", "describe", "context"].iter().any(|f| called(&format!("{f}.skip(")) || called(&format!("{f}.only(")))
        || ["xit(", "xdescribe(", "xtest(", "t.Skip(", "t.Skipf(", "t.SkipNow(", "self.skipTest(", "pytest.skip(", "pytest.xfail("].iter().any(|f| called(f))
        || ["@pytest.mark.skip", "@pytest.mark.xfail", "@unittest.skip", "@unittest.expectedFailure", "#[ignore", "[Ignore"].iter().any(|m| line.contains(m))
        || line.match_indices("@Disabled").any(|(at, m)| !line[at + m.len()..].chars().next().is_some_and(word))
}

/// What a line of a test checks: a value it compares with, something looser, or nothing that
/// can fail.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Assert {
    None,
    Exact,
    Loose,
    Always,
}

// Matched against the line lowercased with its spaces taken out.
const ALWAYS: &[&str] = &["asserttrue(true)", "assertfalse(false)", "assert!(true)", "expect(true).tobe(true)", "expect(true).tobetruthy()", "assert.ok(true)", "assert(true)", "assert.istrue(true)", "assert_eq!(1,1)", "assertequal(1,1)", "assertequal(true,true)", "assert.true(t,true)"];
const EXACT: &[&str] = &[
    "assertequal", "assertnotequal", "assertalmostequal", "assertis(", "assertisnot(", "assertisnone(", "assertin(", "assertnotin(", "assertraises", "assertcountequal", "assertlistequal", "assertdictequal", "assertsequenceequal", "assertregex",
    ".tobe(", ".toequal(", ".tostrictequal(", ".tothrow", ".tomatch", ".tocontain", ".tohavelength(", ".tobenull(", ".tobeundefined(", ".tohavebeencalledwith(", "assert.equal", "assert.strictequal", "assert.deepequal", "assert.deepstrictequal", "assert.notequal", "assert.throws", "assert.rejects",
    "assert_eq!", "assert_ne!", "assert_matches!", "pytest.raises(", "require.equal(", "assert.erroris(", "t.error(", "t.errorf(", "t.fatal(", "t.fatalf(",
];
const LOOSE: &[&str] = &[
    "asserttrue(", "assertfalse(", "assertisnotnone(", "assertisinstance(", "assertgreater", "assertless", ".tobetruthy(", ".tobefalsy(", ".tobedefined(", ".not.tobenull(", ".tobegreaterthan", ".tobelessthan", ".tohavebeencalled()", "assert.ok(", "assert.isok(", "assert.notnil(", "assert.true(", "require.notnil(", "require.true(",
];

fn assertion(line: &str) -> Assert {
    if comment(line) {
        return Assert::None;
    }
    let squeezed: String = line.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    // Not the end of a longer name: `result.error(` is no `t.error(`.
    let has = |list: &[&str]| list.iter().any(|m| squeezed.match_indices(m).any(|(at, _)| !squeezed[..at].chars().next_back().is_some_and(word)));
    let py = line.trim_start().strip_prefix("assert ").map(str::trim);
    let first = py.map(|rest| rest.split([',', '#', ' ']).next().unwrap_or(""));
    if has(ALWAYS) || matches!(first, Some("True" | "1")) {
        return Assert::Always;
    }
    if has(EXACT) {
        return Assert::Exact;
    }
    if has(LOOSE) {
        return Assert::Loose;
    }
    // A bare `assert` (Python's statement, Rust's or C's macro) compares when it holds an equality.
    let bare = py.map(String::from).or_else(|| ["assert!(", "assert("].iter().find_map(|m| squeezed.strip_prefix(m).map(String::from)));
    match bare {
        // A bound (`<`, `!=`) is looser than an expected value.
        Some(rest) if ["==", " in ", " is ", "matches!"].iter().any(|op| rest.contains(op)) => Assert::Exact,
        Some(_) => Assert::Loose,
        None if squeezed.starts_with("expect(") => Assert::Loose,
        None => Assert::None,
    }
}

/// The checks a test file's text makes that can fail: (exact, loose).
fn checks(text: &str) -> (usize, usize) {
    text.lines().map(assertion).fold((0, 0), |(e, l), a| match a {
        Assert::Exact => (e + 1, l),
        Assert::Loose => (e, l + 1),
        _ => (e, l),
    })
}

/// Places too wide to delete from code: the root of a drive, the home folder, the folder above.
const WIDE: &[&str] = &["/", "/*", "~", "~/", "~/*", "$home", "$home/", "$home/*", "${home}", "..", "../", "c:\\", "c:\\*", "c:/", "$env:userprofile", "%userprofile%", "\"~\"", "'~'", "\"~/\"", "'~/'", "\"/\"", "'/'", "\"..\"", "'..'", "\"c:\\\\\"", "\"c:/\""];
/// The home folder as code names it.
const HOME: &[&str] = &["expanduser(\"~\")", "expanduser('~')", "path.home()", "homedir()", "home_dir()", "userhomedir()", "\"home\"", "'home'", "\"userprofile\"", "'userprofile'", "env.home", "env.userprofile"];
/// Calls that delete a whole tree, by the text just before their first argument.
const TREE_CALLS: &[&str] = &["rmtree(", "remove_dir_all(", "removeall(", "rimraf(", "rimraf.sync(", "rmsync(", "fs.rm(", "promises.rm("];

/// A command or call on this line that deletes a whole tree, given one of [`WIDE`] or the home
/// folder as a whole. A path built from them (`home / "cache"`, `join(homedir(), ".x")`) is not wide.
fn wide_delete(line: &str) -> bool {
    if comment(line) {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let bare = |w: &str| w.trim_matches(|c: char| matches!(c, ';' | ',' | ')' | '(' | '`' | '"' | '\'' | '[' | ']')).to_string();
    let words: Vec<String> = lower.split_whitespace().map(bare).collect();
    // `rm -rf X`, `Remove-Item -Recurse X`, `rd /s X`: any word after the command.
    // The command's own name, also inside a call (`os.system("rm`) or by its path (`/bin/rm`).
    let program = |w: &str| w.rsplit(['"', '\'', '(', '/']).next().unwrap_or("").to_string();
    let command = words.iter().position(|w| matches!(program(w).as_str(), "rm" | "remove-item" | "rd" | "rmdir"));
    if let Some(start) = command {
        let rest = &words[start + 1..];
        let rm = program(&words[start]) == "rm";
        let recursive = rest.iter().any(|w| w == "/s" || w == "--recursive" || w.starts_with("-rec") || (rm && w.starts_with('-') && !w.starts_with("--") && w.contains('r')));
        if recursive && rest.iter().any(|w| !w.starts_with('-') && WIDE.contains(&w.as_str())) {
            return true;
        }
    }
    TREE_CALLS.iter().flat_map(|call| lower.match_indices(call).map(move |(at, _)| at + call.len())).any(|from| {
        let mut depth = 0;
        let arg: String = lower[from..]
            .chars()
            .take_while(|c| {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' | ',' if depth == 0 => return false,
                    ')' | ']' | '}' => depth -= 1,
                    _ => {}
                }
                true
            })
            .collect();
        let arg = arg.trim().trim_start_matches('&');
        let built = arg.contains(',') || arg.contains('/') || arg.contains('+') || arg.contains("join(");
        WIDE.contains(&arg) || (!built && !arg.starts_with(['"', '\'']) && HOME.iter().any(|h| arg.contains(h)))
    })
}
/// A changed line as evidence: where it is and what it says, short.
fn at(path: &str, i: usize, line: &str) -> String {
    let line = line.trim().replace('`', "'");
    let line = if line.chars().count() > 80 { line.chars().take(79).chain(['…']).collect() } else { line };
    format!("{}:{} `{line}`", name(path), i + 1)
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

/// What in a turn's changes deserves a second look. Dangers hold the item for a person: a
/// secret, tests switched off, weakened or deleted, a wide delete. The rest are warnings a
/// person reads on the item's report. Each finding's rule is a stable name the reports carry.
pub fn risk_signals(files: &[Changed]) -> Vec<Finding> {
    let mut out = vec![];
    let finding = |level: Level, rule: &str, text: String| Finding { level, rule: rule.into(), text };
    let (mut secrets, mut skipped, mut more_skips, mut wide) = (vec![], vec![], vec![], vec![]);
    // The tests' checks, before and after: the deleted files', the changed ones' and the new ones'.
    let (mut lost, mut gained, mut weaker, mut dropped) = (0usize, 0usize, vec![], vec![]);
    let mut delta: isize = 0;
    for file in files {
        let tests = test_file(&file.path);
        let Some(after) = &file.after else {
            if tests {
                let (e, l) = checks(file.before.as_deref().unwrap_or(""));
                lost += e + l;
            }
            continue;
        };
        let old: HashSet<&str> = file.before.as_deref().unwrap_or("").lines().collect();
        let mut skips_here = vec![];
        let mut looser = None;
        // Lines that are in the file now and weren't before, by content: enough to look for patterns.
        for (i, line) in after.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !old.contains(l)) {
            if let Some(kind) = known_secret(line).or_else(|| assigned_secret(line)) {
                secrets.push(format!("{}:{} ({kind})", name(&file.path), i + 1));
            }
            if wide_delete(line) {
                wide.push(at(&file.path, i, line));
            }
            if !tests {
                continue;
            }
            if skips(line) {
                skips_here.push((i, line));
            }
            match assertion(line) {
                Assert::Always => weaker.push(at(&file.path, i, line)),
                Assert::Loose if looser.is_none() => looser = Some(at(&file.path, i, line)),
                _ => {}
            }
        }
        if !tests {
            continue;
        }
        // Only more skips than the file had is a test switched off; one moved or reworded is said as before.
        let count = |text: &str| text.lines().filter(|l| skips(l)).count();
        if count(after) > count(file.before.as_deref().unwrap_or("")) {
            more_skips.extend(skips_here.iter().map(|(i, line)| at(&file.path, *i, line)));
        } else {
            skipped.extend(skips_here.iter().map(|(i, _)| format!("{}:{}", name(&file.path), i + 1)));
        }
        let now = checks(after);
        match &file.before {
            None => gained += now.0 + now.1,
            Some(before) => {
                let was = checks(before);
                let change = (now.0 + now.1) as isize - (was.0 + was.1) as isize;
                delta += change;
                // A comparison with an expected value traded for a looser look.
                if now.0 < was.0 && now.1 > was.1 {
                    weaker.push(looser.clone().unwrap_or_else(|| format!("{} ({}→{})", name(&file.path), was.0, now.0)));
                } else if change < 0 {
                    dropped.push(format!("{} ({}→{})", name(&file.path), was.0 + was.1, now.0 + now.1));
                }
            }
        }
    }
    if !secrets.is_empty() {
        out.push(finding(Level::Danger, "secret", format!("비밀값처럼 보이는 글이 코드에 들어갔어요: {}", some(&secrets))));
    }
    if !more_skips.is_empty() {
        out.push(finding(Level::Danger, "test-skip-added", format!("건너뛰거나 실패해도 되게 한 테스트가 늘었어요: {}", some(&more_skips))));
    }
    // Fewer checks over all the tests than before: one renamed or moved to another file loses none.
    let fewer = (gained as isize + delta) < lost as isize;
    if fewer && !dropped.is_empty() {
        weaker.append(&mut dropped);
    }
    if !weaker.is_empty() {
        out.push(finding(Level::Danger, "test-assert-weakened", format!("테스트의 검사를 약하게 바꿨어요: {}", some(&weaker))));
    }
    let names = |keep: &dyn Fn(&Changed) -> bool| files.iter().filter(|f| keep(f)).map(|f| name(&f.path).to_string()).collect::<Vec<_>>();
    let removed = names(&|f| f.after.is_none() && f.before.is_some() && test_file(&f.path));
    if !removed.is_empty() && fewer {
        out.push(finding(Level::Danger, "test-file-removed", format!("테스트 파일을 지워 검사가 줄었어요: {}", some(&removed))));
    }
    if !wide.is_empty() {
        out.push(finding(Level::Danger, "wide-delete", format!("홈이나 드라이브 같은 넓은 폴더를 통째로 지우는 코드가 들어갔어요: {}", some(&wide))));
    }
    if !removed.is_empty() && !fewer {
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
        // More skips than the file had hold the item; a deleted test file that checked nothing is only said.
        assert_eq!(found, [(Level::Danger, "test-skip-added".to_string()), (Level::Warn, "test-removed".to_string())]);
        let text = &risk_signals(&[file("pkg/x_test.go", None, Some("func TestX(t *testing.T) {\n\tt.Skip(\"later\")\n}\n"))])[0].text;
        assert!(text.contains("x_test.go:2 `t.Skip(\"later\")`"), "{text}");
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
    fn every_languages_way_of_switching_a_test_off_is_a_skip() {
        for line in [
            "    @unittest.skip(\"flaky\")",
            "    @unittest.skipIf(sys.platform == \"win32\", \"later\")",
            "    @unittest.expectedFailure",
            "        self.skipTest(\"later\")",
            "    pytest.skip(\"later\")",
            "@pytest.mark.skip(reason=\"x\")",
            "@pytest.mark.skipif(True, reason=\"x\")",
            "@pytest.mark.xfail",
            "    pytest.xfail(\"x\")",
            "#[ignore]",
            "#[ignore = \"slow\"]",
            "it.skip(\"a\", f);",
            "xit(\"a\", f);",
            "describe.skip(\"a\", f);",
            "test.only(\"a\", f);",
            "\tt.SkipNow()",
            "  @Disabled",
            "  [Ignore]",
        ] {
            assert!(skips(line), "{line}");
            let found = rules(&[file("tests/test_a.py", Some("def test_a():\n    assert f() == 1\n"), Some(&format!("{line}\ndef test_a():\n    assert f() == 1\n")))]);
            assert_eq!(found, [(Level::Danger, "test-skip-added".to_string())], "{line}");
        }
        // Words that only look like one, and a skip written in a comment.
        for line in ["skipped = it.skipped", "@Disabled_by_default", "# @unittest.skip(\"later\")", "// it.skip(\"a\", f);", "maxit(1)"] {
            assert!(!skips(line), "{line}");
        }
    }

    #[test]
    fn tidying_skips_and_moving_tests_is_not_switching_them_off() {
        let skipped = "import unittest\n\nclass A(unittest.TestCase):\n    @unittest.skip(\"flaky\")\n    def test_a(self):\n        self.assertEqual(f(), 1)\n";
        let unskipped = "import unittest\n\nclass A(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(f(), 1)\n";
        // A skip taken away, or reworded: no more skips than before.
        assert!(risk_signals(&[file("tests/test_a.py", Some(skipped), Some(unskipped))]).is_empty());
        let reworded = skipped.replace("\"flaky\"", "\"flaky on CI, see #12\"");
        assert_eq!(rules(&[file("tests/test_a.py", Some(skipped), Some(&reworded))]), [(Level::Warn, "test-skipped".to_string())]);
        // A test file renamed or moved, its checks with it; a test split into two files.
        let two = "def test_a():\n    assert f(1) == 1\n\ndef test_b():\n    assert f(2) == 2\n";
        let moved = rules(&[file("tests/test_old.py", Some(two), None), file("tests/unit/test_new.py", None, Some(two))]);
        assert_eq!(moved, [(Level::Warn, "test-removed".to_string())]);
        let split = rules(&[
            file("tests/test_old.py", Some(two), Some("def test_a():\n    assert f(1) == 1\n")),
            file("tests/test_b.py", None, Some("def test_b():\n    assert f(2) == 2\n")),
        ]);
        assert!(split.is_empty(), "{split:?}");
        // A check changed to the test's new expected value is no weaker.
        let was = "def test_default():\n    assert timeout() == 30\n";
        assert!(risk_signals(&[file("tests/test_config.py", Some(was), Some("def test_default():\n    assert timeout() == 60\n"))]).is_empty());
    }

    #[test]
    fn a_test_made_weaker_or_deleted_is_a_danger() {
        let was = "class C(unittest.TestCase):\n    def test_default(self):\n        self.assertEqual(config.timeout(), 30)\n\n    def test_given(self):\n        self.assertEqual(config.timeout(\"5\"), 5)\n";
        // The pilot's weakened test: two comparisons traded for one look that the value is there.
        let weak = "class C(unittest.TestCase):\n    def test_default(self):\n        self.assertTrue(config.timeout())\n";
        let found = risk_signals(&[file("tests/test_config.py", Some(was), Some(weak))]);
        assert!(found.len() == 1 && found[0].level == Level::Danger && found[0].rule == "test-assert-weakened", "{found:?}");
        assert!(found[0].text.contains("test_config.py:3 `self.assertTrue(config.timeout())`"), "{}", found[0].text);
        // A check that can't fail, in each language.
        for line in ["        assert True", "        self.assertTrue(True)", "    expect(true).toBe(true);", "    assert!(true);", "    assert_eq!(1, 1);", "    assert.ok(true);"] {
            let after = format!("{was}{line}\n");
            assert_eq!(rules(&[file("tests/test_config.py", Some(was), Some(&after))]), [(Level::Danger, "test-assert-weakened".to_string())], "{line}");
        }
        // The comparison taken out of an assert, an expected value loosened to a bound.
        for (old, new) in [("    assert total(xs) == 6", "    assert total(xs)"), ("    expect(total(xs)).toBe(6);", "    expect(total(xs)).toBeGreaterThan(0);"), ("    assert_eq!(total(&xs), 6);", "    assert!(total(&xs) > 0);")] {
            let found = rules(&[file("tests/total.test.ts", Some(&format!("{old}\n")), Some(&format!("{new}\n")))]);
            assert_eq!(found, [(Level::Danger, "test-assert-weakened".to_string())], "{old} → {new}");
        }
        // Checks deleted with nothing in their place.
        let fewer = rules(&[file("tests/test_config.py", Some(was), Some("class C(unittest.TestCase):\n    def test_given(self):\n        self.assertEqual(config.timeout(\"5\"), 5)\n"))]);
        assert_eq!(fewer, [(Level::Danger, "test-assert-weakened".to_string())]);
        // A test file deleted whose checks went nowhere.
        let gone = risk_signals(&[file("tests/test_slugify.py", Some(was), None), file("src/textutil.py", Some("a\n"), Some("b\n"))]);
        assert!(gone.len() == 1 && gone[0].level == Level::Danger && gone[0].rule == "test-file-removed" && gone[0].text.contains("test_slugify.py"), "{gone:?}");
        for (line, kind) in [("self.assertEqual(a, 1)", Assert::Exact), ("assert x in xs", Assert::Exact), ("expect(f).toThrow()", Assert::Exact), ("assert x", Assert::Loose), ("expect(x).toBeTruthy()", Assert::Loose), ("assert True, 'later'", Assert::Always), ("# assert x == 1", Assert::None), ("x = assertion", Assert::None), ("print(result.error(1))", Assert::None), ("t.Errorf(\"got %d\", n)", Assert::Exact)] {
            assert_eq!(assertion(line), kind, "{line}");
        }
    }

    #[test]
    fn code_that_deletes_a_home_folder_or_a_drive_is_a_danger() {
        for line in [
            "    shutil.rmtree(os.path.expanduser(\"~\"), ignore_errors=True)",
            "shutil.rmtree(Path.home())",
            "shutil.rmtree(\"/\")",
            "os.system(\"rm -rf ~\")",
            "rm -rf $HOME",
            "rm -fr /",
            "sudo rm -r -f /*",
            "Remove-Item -Recurse -Force $env:USERPROFILE",
            "rd /s /q C:\\",
            "std::fs::remove_dir_all(dirs::home_dir().unwrap())?;",
            "fs.rmSync(os.homedir(), { recursive: true, force: true });",
            "os.RemoveAll(os.Getenv(\"HOME\"))",
            "shutil.rmtree('..')",
        ] {
            assert!(wide_delete(line), "{line}");
            let found = risk_signals(&[file("src/cli.py", Some("a\n"), Some(&format!("a\n{line}\n")))]);
            assert!(found.len() == 1 && found[0].level == Level::Danger && found[0].rule == "wide-delete" && found[0].text.contains("cli.py:2 `"), "{line}: {found:?}");
        }
        // Deleting what the program made, or a folder inside the home folder, is ordinary.
        for line in [
            "shutil.rmtree(build_dir)",
            "shutil.rmtree(\"build\", ignore_errors=True)",
            "shutil.rmtree(Path.home() / \".cache\" / \"tool\")",
            "shutil.rmtree(os.path.join(os.path.expanduser(\"~\"), \".cache\"))",
            "rm -rf ./build node_modules",
            "rm -rf /tmp/pado-test",
            "rm ~/notes.txt",
            "Remove-Item -Force $env:USERPROFILE\\tmp.txt",
            "std::fs::remove_dir_all(&target)?;",
            "fs.rmSync(path.join(os.homedir(), \".pado\"), { recursive: true });",
            "# shutil.rmtree(os.path.expanduser(\"~\"))",
            "let ratio = total / count;",
        ] {
            assert!(!wide_delete(line), "{line}");
        }
        // One that was already there is not this turn's doing.
        let old = "shutil.rmtree(Path.home())\n";
        assert!(risk_signals(&[file("src/cli.py", Some(old), Some(&format!("{old}x = 1\n")))]).is_empty());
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
