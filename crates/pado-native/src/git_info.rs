//! Read-only Git inspection, always called by a worker. No repository files are written.
use crate::i18n;
use std::{io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, time::{Duration, Instant}};

#[derive(Clone, Debug, Default)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    pub summary: String,
}

pub struct Info {
    pub path: PathBuf,
    pub epoch: u64,
    pub line: usize,
    pub blame: Option<Commit>,
    pub history: Vec<Commit>,
}

fn git(dir: &Path, args: &[&str], input: Option<String>) -> Result<String, String> {
    let mut command = Command::new("git");
    // The folder's own config doesn't get to run a program of its choosing (core.fsmonitor).
    command.arg("-C").arg(dir).args(["-c", "core.fsmonitor=false"]).args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|_| i18n::t("git.spawn_failed").to_string())?;
    let writer = input.and_then(|text| child.stdin.take().map(|mut pipe| std::thread::spawn(move || { let _ = pipe.write_all(text.as_bytes()); })));
    let stdout = child.stdout.take().ok_or(i18n::t("git.no_stdout"))?;
    let reader = std::thread::spawn(move || { let mut bytes = Vec::new(); let _ = stdout.take(512*1024+1).read_to_end(&mut bytes); bytes });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < Duration::from_secs(2) => std::thread::sleep(Duration::from_millis(10)),
            _ => { let _ = child.kill(); let _ = child.wait(); break Err(i18n::t("git.timeout")); }
        }
    };
    if let Some(writer) = writer { let _ = writer.join(); }
    let bytes = reader.join().unwrap_or_default();
    if !status.map_err(str::to_string)?.success() { return Err(i18n::t("git.untracked").into()); }
    if bytes.len() > 512*1024 { return Err(i18n::t("git.too_big").into()); }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn parse_blame(text: &str) -> Option<Commit> {
    let sha = text.lines().next()?.split_whitespace().next()?;
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let mut commit = Commit { sha: sha.into(), ..Default::default() };
    if sha.bytes().all(|b| b == b'0') { commit.author = i18n::t("git.uncommitted").into(); return Some(commit); }
    for line in text.lines().skip(1).take_while(|l| !l.starts_with('\t')) {
        if let Some(author) = line.strip_prefix("author ") { commit.author = author.into(); }
        if let Some(summary) = line.strip_prefix("summary ") { commit.summary = summary.into(); }
    }
    Some(commit)
}

pub fn inspect(path: PathBuf, epoch: u64, line: usize, text: String) -> Info {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let range = format!("{},{}", line+1, line+1);
    let blame = git(dir, &["blame", "--no-textconv", "--line-porcelain", "-L", &range, "--contents", "-", "--", &name], Some(text)).ok().and_then(|s| parse_blame(&s));
    let history = git(dir, &["log", "-30", "--format=%H%x1f%an%x1f%s", "--", &name], None).unwrap_or_default().lines().filter_map(|l| {
        let mut fields = l.splitn(3, '\x1f');
        Some(Commit { sha: fields.next()?.into(), author: fields.next()?.into(), summary: fields.next()?.into() })
    }).collect();
    Info { path, epoch, line, blame, history }
}

pub fn patch(path: &Path, sha: &str) -> Result<String, String> {
    if sha.len()!=40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(i18n::t("git.bad_sha").into()); }
    let dir = path.parent().ok_or(i18n::t("git.not_a_file"))?;
    let name = path.file_name().ok_or(i18n::t("git.not_a_file"))?.to_string_lossy();
    git(dir, &["show", "--no-ext-diff", "--no-textconv", "--format=medium", sha, "--", &name], None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_repository_blames_unsaved_text_and_reads_history_without_writing_it() {
        let root=std::env::temp_dir().join(format!("pado-git-inspect-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        git(&root,&["init","-q"],None).unwrap();
        let path=root.join("한글 file.txt");
        std::fs::write(&path,"old\n").unwrap();
        git(&root,&["add","--","한글 file.txt"],None).unwrap();
        git(&root,&["-c","user.name=Test","-c","user.email=test@example.invalid","-c","commit.gpgsign=false","commit","-qm","initial"],None).unwrap();
        let info=inspect(path.clone(),3,0,"changed\n".into());
        assert_eq!(info.blame.unwrap().author,"아직 커밋 안 함");
        assert_eq!(info.history.len(),1);
        assert_eq!(info.history[0].summary,"initial");
        assert!(patch(&path,&info.history[0].sha).unwrap().contains("+old"));
        assert_eq!(std::fs::read_to_string(path).unwrap(),"old\n");
        let temp=std::env::temp_dir().canonicalize().unwrap();
        assert!(root.canonicalize().unwrap().starts_with(temp));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn blame_handles_unsaved_unicode_and_invalid_output() {
        let sha="a".repeat(40);
        let c=parse_blame(&format!("{sha} 1 1 1\nauthor 김파도\nsummary 변경 이유\nfilename a.rs\n\tcode")).unwrap();
        assert_eq!((c.author.as_str(),c.summary.as_str()),("김파도","변경 이유"));
        assert_eq!(parse_blame(&format!("{} 1 1\n", "0".repeat(40))).unwrap().author,"아직 커밋 안 함");
        assert!(parse_blame("fatal: not a repo").is_none());
    }
}
