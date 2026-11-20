//! What a panic leaves behind: a report in the data folder's `crashes` (the time, Pado's version,
//! where it happened, the message and the stack), with what looks like a secret masked and the
//! user's home folder written `~`. Nothing is sent anywhere. The next start says so once and offers
//! to copy the report. Only the newest [`KEEP`] reports are kept.
//!
//! The release build is stripped, so its stack is mostly addresses; the place (`file:line`) the
//! panic names is always there.
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{App, ClipboardItem, PromptLevel, Window};

use crate::{i18n, ui};

pub const KEEP: usize = 20;
/// A report is cut here: a stack never needs more, and the dialog shows only its head.
const MAX_REPORT: usize = 64 * 1024;
/// The name of the report not yet shown, written next to the reports.
const UNSEEN: &str = "unseen";

/// From now on a panic writes its report to `<data>/crashes` before the usual message on stderr.
pub fn install(data: PathBuf) {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A report that can't be written must not get in the way of the panic itself.
        let _ = record(&data.join("crashes"), &report(info, now_ms()));
        usual(info);
    }));
}

/// The report for `info`, masked, at `now` (milliseconds since 1970).
pub fn report(info: &std::panic::PanicHookInfo, now: u64) -> String {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".into());
    let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
    let thread = std::thread::current().name().unwrap_or("(unnamed)").to_string();
    let text = format!(
        "Pado {} crash report\ntime: {}\nos: {} {}\nthread: {thread}\nplace: {place}\nmessage: {message}\n\nbacktrace:\n{}",
        env!("CARGO_PKG_VERSION"),
        stamp(now, ' ', ':'),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::backtrace::Backtrace::force_capture(),
    );
    clean(&text)
}

/// `text` with secrets masked, the home folder as `~`, and no longer than [`MAX_REPORT`].
fn clean(text: &str) -> String {
    let mut text = pado_core::activity::mask_secrets(text);
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| h.to_string_lossy().into_owned()).filter(|h| h.len() > 3) {
        text = text.replace(&home, "~");
    }
    if text.len() > MAX_REPORT {
        let mut end = MAX_REPORT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n…");
    }
    text
}

/// Writes `report` into `dir` under the time it names, marks it not yet shown, and drops all but
/// the newest [`KEEP`].
pub fn record(dir: &Path, report: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let now = now_ms();
    let mut path = dir.join(format!("{}.txt", stamp(now, '_', '-')));
    // Two panics in the same millisecond (two threads) each keep theirs.
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{}-{n}.txt", stamp(now, '_', '-')));
        n += 1;
    }
    std::fs::write(&path, report)?;
    std::fs::write(dir.join(UNSEEN), path.file_name().unwrap_or_default().to_string_lossy().as_bytes())?;
    prune(dir);
    Ok(path)
}

/// The reports in `dir`, oldest first: their names start with the time.
pub fn reports(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).collect())
        .unwrap_or_default();
    all.sort();
    all
}

fn prune(dir: &Path) {
    let all = reports(dir);
    for old in &all[..all.len().saturating_sub(KEEP)] {
        let _ = std::fs::remove_file(old);
    }
}

/// The report the last run left and nobody has seen, with where it is; `None` from then on.
pub fn take_unseen(dir: &Path) -> Option<(PathBuf, String)> {
    let name = std::fs::read_to_string(dir.join(UNSEEN)).ok()?;
    let _ = std::fs::remove_file(dir.join(UNSEEN));
    let path = dir.join(name.trim());
    // Only a report of ours, by its plain name: the marker is a file anyone could have written.
    if name.trim().contains(['/', '\\']) || path.extension().is_none_or(|e| e != "txt") {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    Some((path, text))
}

/// Tells the user about a crash the last run left, if there is one, and copies its report when
/// they ask.
pub fn tell(data: &Path, window: &mut Window, cx: &mut App) {
    let Some((path, text)) = take_unseen(&data.join("crashes")) else { return };
    let place: String = text.lines().filter(|l| l.starts_with("place: ") || l.starts_with("message: ")).collect::<Vec<_>>().join("\n");
    let detail = i18n::tr!("crash.detail", path = path.display(), place = place);
    let answer = ui::ask(window, PromptLevel::Warning, i18n::t("crash.title"), Some(&detail), &[i18n::t("crash.copy.btn"), i18n::t("crash.close.btn")], cx);
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            let _ = cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
        }
    })
    .detach();
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// "2026-11-20 09:05:03.120Z" in UTC (with `day` between the date and the time and `clock`
/// between its parts), from milliseconds since 1970.
fn stamp(ms: u64, day: char, clock: char) -> String {
    let (secs, milli) = (ms / 1000, ms % 1000);
    let (days, rest) = (secs / 86400, secs % 86400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}{day}{:02}{clock}{:02}{clock}{:02}.{milli:03}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_panic_leaves_a_masked_report_the_next_start_tells_once() {
        let data = temp("panic");
        // The hook is the whole process's: the test puts its own back as soon as its panic is over.
        let before = std::panic::take_hook();
        install(data.clone());
        let caught = std::thread::Builder::new()
            .name("crash-test".into())
            .spawn(|| panic!("broke while saving with token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ab"))
            .unwrap()
            .join();
        std::panic::set_hook(before);
        assert!(caught.is_err());

        let dir = data.join("crashes");
        let (path, text) = take_unseen(&dir).expect("a report the next start shows");
        assert_eq!(reports(&dir), vec![path.clone()]);
        assert!(text.starts_with(&format!("Pado {} crash report\ntime: ", env!("CARGO_PKG_VERSION"))), "{text}");
        assert!(text.contains("thread: crash-test"), "{text}");
        assert!(text.contains("place: crates") && text.contains("crash.rs:"), "{text}");
        assert!(text.contains("message: broke while saving with token ***"), "{text}");
        assert!(!text.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ab"), "{text}");
        assert!(text.contains("backtrace:\n"), "{text}");
        // Shown once: the next start after that says nothing.
        assert!(take_unseen(&dir).is_none());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_notice_reads_in_both_languages() {
        for lang in [i18n::Choice::Ko, i18n::Choice::En] {
            i18n::choose(lang);
            let detail = i18n::tr!("crash.detail", path = "C:/x/crashes/a.txt", place = "place: a.rs:1:1");
            assert!(detail.contains("C:/x/crashes/a.txt") && detail.ends_with("place: a.rs:1:1"), "{detail}");
            assert!(!i18n::t("crash.title").is_empty() && !i18n::t("crash.copy.btn").is_empty());
        }
        i18n::choose(i18n::Choice::Ko);
        assert_eq!(i18n::t("crash.title"), "지난번에 비정상 종료됐어요");
        assert_eq!(i18n::t("crash.copy.btn"), "보고서 복사");
    }

    #[test]
    fn only_the_newest_twenty_are_kept() {
        let dir = temp("keep");
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..25 {
            std::fs::write(dir.join(format!("2026-01-01_00-00-{n:02}.000Z.txt")), "old").unwrap();
        }
        let newest = record(&dir, "new").unwrap();
        let left = reports(&dir);
        assert_eq!(left.len(), KEEP);
        assert_eq!(left.last(), Some(&newest));
        assert!(!dir.join("2026-01-01_00-00-05.000Z.txt").exists() && dir.join("2026-01-01_00-00-06.000Z.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_marker_only_points_at_a_report_beside_it() {
        let dir = temp("marker");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(UNSEEN), "..\\settings.json").unwrap();
        assert!(take_unseen(&dir).is_none());
        assert!(take_unseen(&dir).is_none(), "the marker is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_are_cut_and_the_home_folder_hidden() {
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap();
        let text = clean(&format!("at {home}\\src\\a.rs\n{}", "x".repeat(MAX_REPORT * 2)));
        assert!(text.starts_with("at ~\\src\\a.rs"), "{}", &text[..40]);
        assert!(text.len() <= MAX_REPORT + 4);
        assert_eq!(stamp(1_763_629_503_120, ' ', ':'), "2025-11-20 09:05:03.120Z");
    }
}
