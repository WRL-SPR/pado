//! Who last changed each line of a file (git blame), for the line note in the editor. The editor's
//! text is blamed as it is, so unsaved lines show as not yet committed instead of shifting the rest.
//! Commits an agent helped write (a Co-Authored-By trailer naming one) are marked as such.
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use tauri::{AppHandle, State};

use crate::fs::{check_place, Workspaces};
use crate::worktree::git;

/// What a not-yet-committed line is blamed on.
const UNCOMMITTED: &str = "0000000000000000000000000000000000000000";

/// Agents recognised in a Co-Authored-By trailer, with the name the editor shows.
const AGENTS: [(&str, &str); 7] = [
    ("anthropic.com", "Claude"),
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("openai.com", "Codex"),
    ("copilot", "GitHub Copilot"),
    ("gemini", "Gemini"),
    ("opencode", "OpenCode"),
];

#[derive(Serialize, Clone, Default, PartialEq, Debug)]
pub struct Commit {
    sha: String,
    author: String,
    /// Seconds since 1970.
    time: i64,
    summary: String,
    /// The agent that helped write it, if a trailer names one.
    agent: Option<String>,
}

#[derive(Serialize)]
pub struct Blame {
    /// `null` for lines not committed yet.
    commits: Vec<Option<Commit>>,
    /// For each line of the text, its commit's index in `commits`.
    lines: Vec<usize>,
}

/// Reads `git blame --porcelain` output.
fn parse(out: &str) -> Blame {
    let mut commits: Vec<Option<Commit>> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut lines = Vec::new();
    let mut current: Option<usize> = None;
    for line in out.lines() {
        // The line's own text closes its entry.
        if line.starts_with('\t') {
            if let Some(i) = current {
                lines.push(i);
            }
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            let i = *index.entry(key.to_string()).or_insert_with(|| {
                commits.push((key != UNCOMMITTED).then(|| Commit { sha: key.to_string(), ..Default::default() }));
                commits.len() - 1
            });
            current = Some(i);
            continue;
        }
        let Some(Some(c)) = current.and_then(|i| commits.get_mut(i)) else { continue };
        match key {
            "author" => c.author = value.to_string(),
            "author-time" => c.time = value.parse().unwrap_or(0),
            "summary" => c.summary = value.to_string(),
            _ => {}
        }
    }
    Blame { commits, lines }
}

/// The agent a commit message's Co-Authored-By trailers name, if any.
fn agent_of(message: &str) -> Option<String> {
    message.lines().filter_map(|l| {
        let (key, who) = l.split_once(':')?;
        key.trim().eq_ignore_ascii_case("co-authored-by").then(|| who.to_lowercase())
    }).find_map(|who| AGENTS.iter().find(|(mark, _)| who.contains(mark)).map(|(_, name)| name.to_string()))
}

fn blame(path: &str, text: &str) -> Result<Blame, String> {
    let file = Path::new(path);
    let (Some(dir), Some(name)) = (file.parent().and_then(Path::to_str), file.file_name().and_then(|n| n.to_str())) else {
        return Err("파일 경로가 아니에요".into());
    };
    let out = git(dir, &["blame", "--porcelain", "--contents", "-", "--", name], Some(text.as_bytes()))?;
    if !out.status.success() {
        // Not in a repository, or a file git does not track: no notes, not an error.
        return Ok(Blame { commits: vec![], lines: vec![] });
    }
    let mut result = parse(&String::from_utf8_lossy(&out.stdout));
    let shas: Vec<&str> = result.commits.iter().flatten().map(|c| c.sha.as_str()).collect();
    if !shas.is_empty() {
        let mut args = vec!["log", "--no-walk=unsorted", "--format=%H%x1f%B%x1e"];
        args.extend(shas.iter().copied());
        let messages = git(dir, &args, None)?;
        let agents: HashMap<String, String> = String::from_utf8_lossy(&messages.stdout)
            .split('\x1e')
            .filter_map(|m| m.trim().split_once('\x1f'))
            .filter_map(|(sha, body)| Some((sha.to_string(), agent_of(body)?)))
            .collect();
        for c in result.commits.iter_mut().flatten() {
            c.agent = agents.get(&c.sha).cloned();
        }
    }
    Ok(result)
}

/// Who last changed each line of `path`, whose current text (maybe unsaved) is `text`.
#[tauri::command]
pub async fn git_blame(app: AppHandle, state: State<'_, Workspaces>, path: String, text: String) -> Result<Blame, String> {
    check_place(&app, &state, &path)?;
    tauri::async_runtime::spawn_blocking(move || blame(&path, &text)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_porcelain_blame() {
        let sha = "a".repeat(40);
        let out = format!(
            "{sha} 1 1 2\nauthor 김파도\nauthor-mail <p@x>\nauthor-time 1700000000\nsummary 첫 커밋\nfilename a.txt\n\tone\n\
             {sha} 2 2\nfilename a.txt\n\ttwo\n\
             {UNCOMMITTED} 3 3 1\nauthor Not Committed Yet\nsummary Version of a.txt from -\nfilename a.txt\n\tthree\n"
        );
        let b = parse(&out);
        assert_eq!(b.lines, vec![0, 0, 1]);
        let c = b.commits[0].as_ref().unwrap();
        assert_eq!((c.author.as_str(), c.time, c.summary.as_str()), ("김파도", 1700000000, "첫 커밋"));
        assert!(b.commits[1].is_none());
    }

    #[test]
    fn finds_the_agent_in_trailers() {
        assert_eq!(agent_of("Fix\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"), Some("Claude".into()));
        assert_eq!(agent_of("Fix\n\nco-authored-by: Copilot <copilot@github.com>"), Some("GitHub Copilot".into()));
        assert_eq!(agent_of("Fix\n\nCo-Authored-By: 홍길동 <h@x>"), None);
        assert_eq!(agent_of("Mention claude in the body only"), None);
    }
}
