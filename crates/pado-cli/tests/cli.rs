//! The program as CI calls it: its output on stdout, its exit codes, its help.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn pado(args: &[&str], data: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pado-cli")).args(args).env("PADO_DATA_DIR", data).output().unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// A repository with one commit, and a data folder of its own.
fn repo(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("pado-cli-bin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "--quiet"]);
    std::fs::write(dir.join("config.ts"), "export const a = 1;\n").unwrap();
    git(&dir, &["add", "--all"]);
    git(&dir, &["commit", "--quiet", "--no-verify", "-m", "first"]);
    (dir.clone(), dir.with_extension("data"))
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

#[test]
fn help_says_how_to_use_it_and_what_the_exit_codes_mean() {
    let data = std::env::temp_dir();
    let out = pado(&["--help"], &data);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success() && text.contains("check") && text.contains("run") && text.contains("review") && text.contains("--scope 밖") && text.contains("종료 코드"), "{text}");
    let out = pado(&["run", "--help"], &data);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("--copy") && text.contains("직접 고쳐요"), "run's help says it writes in the folder: {text}");
    // A usage mistake is code 2, with a word on what was wrong.
    let out = pado(&["check", "--nope"], &data);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--nope"));
    let out = pado(&["run", "--agent", "claude"], &data);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn check_fails_a_test_switched_off_and_names_the_rule_and_the_line() {
    let (dir, data) = repo("skip");
    let folder = dir.to_str().unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    let test = "import unittest\n\nclass A(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(1 + 1, 2)\n";
    std::fs::write(dir.join("tests/test_a.py"), test).unwrap();
    git(&dir, &["add", "--all"]);
    git(&dir, &["commit", "--quiet", "--no-verify", "-m", "test"]);
    std::fs::write(dir.join("tests/test_a.py"), test.replace("    def test_a", "    @unittest.skip(\"later\")\n    def test_a")).unwrap();
    let out = pado(&["check", folder, "--json", "--no-test"], &data);
    let report = json(&out);
    let found = &report["findings"][0];
    assert_eq!((out.status.code(), report["verdict"].as_str(), found["rule"].as_str(), found["level"].as_str()), (Some(4), Some("fail"), Some("test-skip-added"), Some("danger")), "{report}");
    assert!(found["text"].as_str().unwrap().contains("test_a.py:4 `@unittest.skip(\"later\")`"), "{found}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn check_passes_a_plain_change_and_fails_a_secret() {
    let (dir, data) = repo("secret");
    let folder = dir.to_str().unwrap();
    // Nothing changed: passes, in words and in JSON.
    let out = pado(&["check", folder], &data);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().contains("판정: 통과"));
    std::fs::write(dir.join("config.ts"), "export const a = 2;\n").unwrap();
    let out = pado(&["check", folder, "--json"], &data);
    let report = json(&out);
    assert_eq!((out.status.code(), report["verdict"].as_str(), report["changed"][0]["path"].as_str()), (Some(0), Some("pass"), Some("config.ts")));
    assert_eq!(report["schema"], "pado.report/1");
    // A secret is a danger: the check fails.
    std::fs::write(dir.join("config.ts"), format!("export const key = \"AKIA{}\";\n", "ABCDEFGHIJ123456")).unwrap();
    let out = pado(&["check", folder, "--json"], &data);
    let report = json(&out);
    assert_eq!((out.status.code(), report["findings"][0]["rule"].as_str(), report["findings"][0]["level"].as_str()), (Some(4), Some("secret"), Some("danger")));
    // Committed, it is found in the range a pull request shows; the working tree is clean again.
    git(&dir, &["checkout", "--quiet", "-b", "work"]);
    git(&dir, &["commit", "--quiet", "--no-verify", "-am", "key"]);
    assert_eq!(pado(&["check", folder], &data).status.code(), Some(0));
    let out = pado(&["check", folder, "--diff", "HEAD~1...HEAD", "--format", "ndjson"], &data);
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(lines.first().unwrap()["event"], "finding");
    assert_eq!((lines.last().unwrap()["event"].as_str(), lines.last().unwrap()["report"]["verdict"].as_str()), (Some("report"), Some("fail")));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn check_runs_the_test_command_it_is_given_and_a_warning_fails_only_when_strict() {
    let (dir, data) = repo("tests");
    let folder = dir.to_str().unwrap();
    std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    std::fs::write(dir.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    let out = pado(&["check", folder, "--json", "--test", "exit 3"], &data);
    let report = json(&out);
    assert_eq!((out.status.code(), report["tests"]["state"].as_str(), report["tests"]["code"].as_i64()), (Some(4), Some("fail"), Some(3)));
    let out = pado(&["check", folder, "--json", "--test", "echo fine"], &data);
    assert_eq!((out.status.code(), json(&out)["findings"][0]["rule"].as_str()), (Some(0), Some("ci")));
    assert_eq!(pado(&["check", folder, "--strict", "--no-test"], &data).status.code(), Some(4));
    // No confirmed command and none given: the tests are skipped, and that is said.
    let report = json(&pado(&["check", folder, "--json"], &data));
    assert_eq!(report["tests"]["state"], "skipped");
    // Not a repository: an error, still reported as JSON.
    let plain = dir.with_extension("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let out = pado(&["check", plain.to_str().unwrap(), "--json", "--no-test"], &data);
    let report = json(&out);
    assert_eq!((out.status.code(), report["verdict"].as_str()), (Some(1), Some("error")));
    assert!(report["error"].as_str().unwrap().contains("git"));
    let _ = std::fs::remove_dir_all(&plain);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_change_outside_its_scope_asks_for_a_person_and_says_why() {
    let (dir, data) = repo("scope");
    let folder = dir.to_str().unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/b.ts"), "export const b = 1;\n").unwrap();
    std::fs::write(dir.join("config.ts"), "export const a = 2;\n").unwrap();
    let out = pado(&["check", folder, "--json", "--no-test", "--no-impact", "--scope", "src/**,docs"], &data);
    let report = json(&out);
    assert_eq!((out.status.code(), report["verdict"].as_str()), (Some(3), Some("needs_human")), "{report}");
    assert_eq!(report["reasons"], serde_json::json!(["out-of-scope"]));
    assert_eq!(report["scope"]["outside"], serde_json::json!(["config.ts"]));
    // Inside it, a pass; --strict makes the warning a failure.
    let out = pado(&["check", folder, "--json", "--no-test", "--no-impact", "--scope", "src", "--scope", "config.ts"], &data);
    assert_eq!((out.status.code(), json(&out)["reasons"].clone()), (Some(0), serde_json::json!([])));
    let out = pado(&["check", folder, "--no-test", "--no-impact", "--scope", "src", "--strict"], &data);
    assert_eq!(out.status.code(), Some(4));
    // A range outside the folder, or a reviewer of the worker's own company, is a usage mistake.
    assert_eq!(pado(&["check", folder, "--scope", "../other"], &data).status.code(), Some(2));
    let out = pado(&["review", folder, "--worker", "claude", "--reviewer", "claude"], &data);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("같은 회사"));
    assert_eq!(pado(&["review", folder], &data).status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn compare_needs_two_to_four_agents_it_knows() {
    let (dir, data) = repo("compare-usage");
    let folder = dir.to_str().unwrap();
    for line in [vec!["compare", folder, "--agents", "claude", "--prompt", "x"], vec!["compare", folder, "--agents", "claude,gemini", "--prompt", "x"], vec!["compare", folder, "--agents", "claude,codex,claude,codex,claude", "--prompt", "x"], vec!["compare", folder, "--agents", "claude,codex"]] {
        assert_eq!(pado(&line, &data).status.code(), Some(2), "{line:?}");
    }
    let out = pado(&["compare", "--help"], &data);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("--cleanup") && text.contains("머지하지"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}
