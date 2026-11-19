//! The words on Pado's screens, in the user's language. Two catalogues are built in
//! (`assets/i18n/ko.json`, the original, and `en.json`), flat maps from a key such as
//! `settings.editor.font_size.label` to the text. The language is `pado.ui.language` in
//! `settings.json` (`auto`, `ko` or `en`); `auto` follows Windows's display language. Changing it
//! takes effect at the next frame: every screen asks for its words while it is drawn.
//!
//! What pado-core and pado-board say stays Korean, apart from the gate and board lines the screens
//! show, which `core` finds in the `core.*` keys by their Korean text.
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ko,
    En,
}

/// What the user chose: a language, or whatever Windows is shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Auto,
    Ko,
    En,
}

impl Choice {
    pub fn parse(text: &str) -> Self {
        match text {
            "ko" => Self::Ko,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ko => "ko",
            Self::En => "en",
        }
    }
    pub fn lang(self) -> Lang {
        match self {
            Self::Auto => system(),
            Self::Ko => Lang::Ko,
            Self::En => Lang::En,
        }
    }
}

#[cfg(not(test))]
static LANG: AtomicU8 = AtomicU8::new(0);
// Each test has its own, so one that switches to English doesn't change another's words.
#[cfg(test)]
thread_local! {
    static LANG: AtomicU8 = const { AtomicU8::new(0) };
}
static CHOICE: AtomicU8 = AtomicU8::new(0);

fn lang_code() -> u8 {
    #[cfg(not(test))]
    return LANG.load(Ordering::Relaxed);
    #[cfg(test)]
    return LANG.with(|l| l.load(Ordering::Relaxed));
}

fn set_lang_code(code: u8) {
    #[cfg(not(test))]
    LANG.store(code, Ordering::Relaxed);
    #[cfg(test)]
    LANG.with(|l| l.store(code, Ordering::Relaxed));
}
static KO: OnceLock<HashMap<String, String>> = OnceLock::new();
static EN: OnceLock<HashMap<String, String>> = OnceLock::new();

fn catalogue(lang: Lang) -> &'static HashMap<String, String> {
    match lang {
        Lang::Ko => KO.get_or_init(|| serde_json::from_str(include_str!("../assets/i18n/ko.json")).expect("ko.json")),
        Lang::En => EN.get_or_init(|| serde_json::from_str(include_str!("../assets/i18n/en.json")).expect("en.json")),
    }
}

pub fn lang() -> Lang {
    if lang_code() == 1 { Lang::En } else { Lang::Ko }
}

pub fn choice() -> Choice {
    match CHOICE.load(Ordering::Relaxed) {
        1 => Choice::Ko,
        2 => Choice::En,
        _ => Choice::Auto,
    }
}

/// Uses `choice` from now on; the caller redraws.
pub fn choose(choice: Choice) {
    CHOICE.store(match choice { Choice::Auto => 0, Choice::Ko => 1, Choice::En => 2 }, Ordering::Relaxed);
    set_lang_code(if choice.lang() == Lang::En { 1 } else { 0 });
}

/// Windows's display language: Korean when its primary language is, English otherwise.
#[cfg(windows)]
fn system() -> Lang {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: takes nothing and only reads the user's setting.
    let id = unsafe { GetUserDefaultUILanguage() };
    if id & 0x3ff == 0x12 { Lang::Ko } else { Lang::En }
}

#[cfg(not(windows))]
fn system() -> Lang {
    let locale = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    if locale.starts_with("ko") { Lang::Ko } else { Lang::En }
}

/// The text for `key` in the current language, the Korean one when English has none, or the key
/// itself when neither does (a test keeps that from shipping).
pub fn t(key: &'static str) -> &'static str {
    lookup(key).unwrap_or_else(|| {
        debug_assert!(false, "no text for {key}");
        key
    })
}

fn lookup(key: &str) -> Option<&'static str> {
    catalogue(lang()).get(key).or_else(|| catalogue(Lang::Ko).get(key)).map(String::as_str)
}

/// The text for `key` with each `{name}` in it replaced. A key with `.one`/`.other` forms instead
/// is counted by its `n`.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    let text = match lookup(key) {
        Some(text) => text,
        None => match args.iter().find(|(name, _)| *name == "n").and_then(|(_, n)| n.trim().parse::<i64>().ok()) {
            Some(n) => return tf_plural(key, n.unsigned_abs() as usize, args),
            None => {
                debug_assert!(false, "no text for {key}");
                return key.to_string();
            }
        },
    };
    fill(text, args)
}

/// `base.one` when English counts one, `base.other` otherwise (always in Korean), with `{n}` and
/// the other names replaced.
pub fn tf_plural(base: &str, n: usize, args: &[(&str, &str)]) -> String {
    let form = if lang() == Lang::En && n == 1 { "one" } else { "other" };
    let key = format!("{base}.{form}");
    let Some(text) = lookup(&key).or_else(|| lookup(&format!("{base}.other"))) else {
        debug_assert!(false, "no text for {key}");
        return base.to_string();
    };
    let n = n.to_string();
    let mut all = vec![("n", n.as_str())];
    all.extend(args.iter().filter(|(name, _)| *name != "n"));
    fill(text, &all)
}

fn fill(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}').map(|close| (&after[..close], close)).and_then(|(name, close)| args.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v, close))) {
            Some((value, close)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `tf` with the values written the way `format!` takes them: `tr!("key", name = value, ...)`.
macro_rules! tr {
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::tf($key, &[$((stringify!($name), ($value).to_string().as_str())),*])
    };
}
pub(crate) use tr;

/// A line pado-core or pado-board wrote in Korean, in the current language when it is one the
/// screens show: the `core.*` keys whose Korean text (with its `{names}`) matches it.
pub fn core(text: &str) -> Cow<'_, str> {
    if lang() == Lang::Ko {
        return Cow::Borrowed(text);
    }
    core_in(text, 8).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// `core` for each line of a block pado-core or pado-board wrote for an agent: the start-up
/// bundle, the file change notice, the recent context. A line nothing matches (the user's own
/// words, a file's) stays as it is.
pub fn core_lines(text: &str) -> String {
    if lang() == Lang::Ko {
        return text.to_string();
    }
    text.split('\n').map(|line| core(line)).collect::<Vec<_>>().join("\n")
}

/// The line in English, when a `core.*` template matches it. A `{sub_...}` value is itself
/// looked up, `depth` levels down, so a reason made of two of pado-board's phrases reads whole.
fn core_in(text: &str, depth: u8) -> Option<String> {
    for (key, ko) in core_templates() {
        let Some(args) = matches(ko, text) else { continue };
        let values: Vec<Cow<str>> = args
            .iter()
            .map(|(name, value)| match name.starts_with("sub_") && depth > 0 {
                true => core_in(value, depth - 1).map_or(Cow::Borrowed(*value), Cow::Owned),
                false => Cow::Borrowed(*value),
            })
            .collect();
        let pairs: Vec<(&str, &str)> = args.iter().zip(&values).map(|((name, _), value)| (*name, value.as_ref())).collect();
        return Some(tf(key, &pairs));
    }
    None
}

/// The `core.*` keys, the most particular first: the one with the most fixed text.
fn core_templates() -> &'static [(&'static str, &'static str)] {
    static LINES: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    LINES.get_or_init(|| {
        let mut lines: Vec<_> = catalogue(Lang::Ko).iter().filter(|(k, _)| k.starts_with("core.")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let fixed = |template: &str| template.len() - names_in(template).iter().map(|n| n.len() + 2).sum::<usize>();
        lines.sort_by_key(|(k, v)| (std::cmp::Reverse(fixed(v)), *k));
        lines
    })
}

fn names_in(template: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        out.push(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
    }
    out
}

/// The values of `template`'s `{names}` when `text` is that template filled in.
fn matches<'t>(template: &'t str, text: &'t str) -> Option<Vec<(&'t str, &'t str)>> {
    let mut pieces = vec![];
    let mut names = vec![];
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}')? + open;
        pieces.push(&rest[..open]);
        names.push(&rest[open + 1..close]);
        rest = &rest[close + 1..];
    }
    pieces.push(rest);
    let mut at = text.strip_prefix(pieces[0])?;
    let mut out = vec![];
    for (i, name) in names.iter().enumerate() {
        let next = pieces[i + 1];
        // The last value runs to the template's own end, so a `)` inside it isn't taken for the closing one.
        let end = match (next.is_empty(), i + 1 == names.len()) {
            (true, true) => at.len(),
            (true, false) => return None,
            (false, true) => at.strip_suffix(next)?.len(),
            (false, false) => at.find(next)?,
        };
        if end == 0 {
            return None;
        }
        out.push((*name, &at[..end]));
        at = &at[end..];
        at = &at[next.len()..];
    }
    at.is_empty().then_some(out)
}

/// Numbers, sizes and times as the current language writes them.
pub mod fmt {
    use super::{Lang, lang};

    /// `1234567` as `1,234,567`.
    pub fn number(n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::with_capacity(digits.len() + digits.len() / 3);
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
        out
    }

    /// A share as `54.5%`.
    pub fn percent(share: f64) -> String {
        format!("{:.1}%", share * 100.)
    }

    /// A number of bytes as a person reads it.
    pub fn bytes(bytes: u64) -> String {
        let mb = bytes as f64 / (1024. * 1024.);
        if mb >= 1024. { format!("{:.1}GB", mb / 1024.) } else if mb >= 1. { format!("{mb:.0}MB") } else { format!("{}KB", bytes.div_ceil(1024)) }
    }

    /// How long ago, from a number of seconds.
    pub fn ago(seconds: u64) -> String {
        match seconds {
            0..60 => super::t("time.just_now").to_string(),
            60..3600 => tr!("time.minutes_ago", n = seconds / 60),
            3600..86400 => tr!("time.hours_ago", n = seconds / 3600),
            _ => tr!("time.days_ago", n = seconds / 86400),
        }
    }

    /// A day of the year as the screens show it: `11월 19일` or `Nov 19`.
    pub fn date(month: u32, day: u32) -> String {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        match lang() {
            Lang::Ko => format!("{month}월 {day}일"),
            Lang::En => format!("{} {day}", MONTHS[(month.clamp(1, 12) - 1) as usize]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, path::Path};

    fn both() -> (&'static HashMap<String, String>, &'static HashMap<String, String>) {
        (catalogue(Lang::Ko), catalogue(Lang::En))
    }

    fn names(text: &str) -> BTreeSet<&str> {
        let mut out = BTreeSet::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            match after.find('}') {
                Some(close) if !after[..close].is_empty() && after[..close].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                    out.insert(&after[..close]);
                    rest = &after[close + 1..];
                }
                _ => rest = after,
            }
        }
        out
    }

    #[test]
    fn both_catalogues_have_the_same_keys_and_no_empty_text() {
        let (ko, en) = both();
        let ko_keys: BTreeSet<_> = ko.keys().collect();
        let en_keys: BTreeSet<_> = en.keys().collect();
        assert_eq!(ko_keys.difference(&en_keys).collect::<Vec<_>>(), Vec::<&&String>::new(), "only in ko.json");
        assert_eq!(en_keys.difference(&ko_keys).collect::<Vec<_>>(), Vec::<&&String>::new(), "only in en.json");
        for (key, text) in ko.iter().chain(en.iter()) {
            assert!(!text.trim().is_empty(), "{key} is empty");
            assert!(key.split('.').count() >= 2 && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.'), "{key} is not a key name");
        }
    }

    #[test]
    fn a_key_has_the_same_placeholders_in_both() {
        let (ko, en) = both();
        for (key, text) in ko {
            assert_eq!(names(text), names(&en[key]), "{key}");
        }
    }

    /// Every `"..."` key in `i18n::t`, `tf`, `tf_plural` and `tr!` across the crate's source.
    fn used_keys() -> Vec<(String, String)> {
        let mut out = vec![];
        let mut files = vec![];
        rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        for file in files {
            let src = std::fs::read_to_string(&file).unwrap();
            for call in ["t(\"", "tf(\"", "tf_plural(\"", "tr!(\""] {
                let mut from = 0;
                while let Some(at) = src[from..].find(call).map(|a| a + from) {
                    from = at + call.len();
                    let before = src[..at].chars().next_back();
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') && !src[..at].ends_with("i18n::") {
                        continue;
                    }
                    let Some(end) = src[from..].find('"') else { continue };
                    // Only what looks like a key: `t("...")` elsewhere may be another function's.
                    let key = &src[from..from + end];
                    if key.contains('.') && key.starts_with(|c: char| c.is_ascii_lowercase()) && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.') {
                        out.push((file.display().to_string(), key.to_string()));
                    }
                }
            }
        }
        out
    }

    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_key_in_the_source_is_in_the_catalogue() {
        let (ko, _) = both();
        let used = used_keys();
        assert!(used.len() > 100, "the scan found only {} keys", used.len());
        let missing: Vec<_> = used.iter().filter(|(_, key)| !ko.contains_key(key) && !ko.contains_key(&format!("{key}.other"))).collect();
        assert!(missing.is_empty(), "keys not in ko.json: {missing:?}");
    }

    #[test]
    fn buttons_tabs_and_badges_stay_short_in_english() {
        let (_, en) = both();
        for (key, text) in en {
            if [".btn", ".tab", ".badge"].iter().any(|role| key.ends_with(role) || key.contains(&format!("{role}."))) {
                // A `{name}` counts as the four characters or so a number or a size takes.
                let shown = names(text).iter().fold(text.chars().count(), |n, name| n - name.chars().count() - 2 + 4);
                assert!(shown <= 36, "{key} is {shown} characters: {text}");
            }
        }
    }

    /// The Korean string literals left in the crate's source outside tests, comments and logs:
    /// each must be on the allowed list (`assets/i18n/allowed.txt`), and each line there still used.
    #[test]
    fn no_korean_literal_is_left_outside_the_catalogue() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let allowed_text = std::fs::read_to_string(root.join("assets/i18n/allowed.txt")).unwrap_or_default();
        let allowed: BTreeSet<(String, String)> = allowed_text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (file, text) = l.split_once('\t').expect("file<TAB>text");
                (file.to_string(), text.replace("\\n", "\n"))
            })
            .collect();
        let mut files = vec![];
        rust_files(&root.join("src"), &mut files);
        let mut found = BTreeSet::new();
        for file in files {
            let name = file.strip_prefix(root.join("src")).unwrap().to_string_lossy().replace('\\', "/");
            for text in korean_literals(&std::fs::read_to_string(&file).unwrap()) {
                found.insert((name.clone(), text));
            }
        }
        // `PADO_I18N_ALLOW=1` writes down what is left instead, for a deliberate exception.
        if std::env::var_os("PADO_I18N_ALLOW").is_some() {
            let mut text = String::from("# Korean string literals in crates/pado-native/src that do not go through i18n, with why\n# in the commit that added them. One per line: file<TAB>text (a newline as \\n).\n");
            for (file, literal) in &found {
                text.push_str(&format!("{file}\t{}\n", literal.replace('\n', "\\n")));
            }
            std::fs::write(root.join("assets/i18n/allowed.txt"), text).unwrap();
            return;
        }
        let new: Vec<_> = found.difference(&allowed).collect();
        let stale: Vec<_> = allowed.difference(&found).collect();
        assert!(new.is_empty(), "{} Korean literals not through i18n (or add them to allowed.txt): {new:#?}", new.len());
        assert!(stale.is_empty(), "allowed.txt lines no longer in the source: {stale:#?}");
        eprintln!("korean literals left (all allowed): {}", found.len());
    }

    fn korean(text: &str) -> bool {
        text.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c) || ('\u{3131}'..='\u{318e}').contains(&c))
    }

    /// String literals with Hangul in them, outside comments, `#[cfg(test)]` blocks and the
    /// macros that only log or stop the program. Escapes are kept as written, but `\n`.
    fn korean_literals(src: &str) -> Vec<String> {
        const LOGS: [&str; 10] = ["eprintln!(", "println!(", "eprint!(", "print!(", "panic!(", "unreachable!(", "assert!(", "assert_eq!(", "debug_assert!(", ".expect("];
        let b = src.as_bytes();
        let (mut i, mut depth, mut test_depth, mut pending) = (0, 0usize, None, false);
        let mut out = vec![];
        while i < b.len() {
            if src[i..].starts_with("//") {
                i = src[i..].find('\n').map_or(b.len(), |n| i + n);
            } else if src[i..].starts_with("/*") {
                let mut nest = 1;
                i += 2;
                while i < b.len() && nest > 0 {
                    if src[i..].starts_with("/*") { nest += 1; i += 2 } else if src[i..].starts_with("*/") { nest -= 1; i += 2 } else { i += 1 }
                }
            } else if src[i..].starts_with("#[cfg(test)]") {
                pending = true;
                i += 12;
            } else if b[i] == b'{' {
                depth += 1;
                if pending && test_depth.is_none() { test_depth = Some(depth) }
                pending = false;
                i += 1;
            } else if b[i] == b'}' {
                if test_depth == Some(depth) { test_depth = None }
                depth -= 1;
                i += 1;
            } else if b[i] == b';' {
                pending = false;
                i += 1;
            } else if b[i] == b'\'' {
                // A char ('a', '\n', '\u{..}') or a lifetime.
                if b.get(i + 1) == Some(&b'\\') { i = src[i + 2..].find('\'').map_or(b.len(), |n| i + 3 + n) }
                else if let Some(c) = src[i + 1..].chars().next() { i += if src[i + 1 + c.len_utf8()..].starts_with('\'') { 2 + c.len_utf8() } else { 1 } }
                else { i += 1 }
            } else if b[i] == b'"' || (b[i] == b'r' && (b.get(i + 1) == Some(&b'"') || b.get(i + 1) == Some(&b'#')) && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))) {
                let start = i;
                let text;
                if b[i] == b'r' {
                    let hashes = src[i + 1..].bytes().take_while(|&c| c == b'#').count();
                    if b.get(i + 1 + hashes) != Some(&b'"') { i += 1; continue }
                    let body = i + 2 + hashes;
                    let close = format!("\"{}", "#".repeat(hashes));
                    let end = src[body..].find(&close).map_or(b.len(), |n| body + n);
                    text = src[body..end].to_string();
                    i = end + close.len();
                } else {
                    let mut j = i + 1;
                    while j < b.len() && b[j] != b'"' { j += if b[j] == b'\\' { 2 } else { 1 } }
                    text = src[i + 1..j].replace("\\n", "\n");
                    i = j + 1;
                }
                let mut from = start.saturating_sub(60);
                while !src.is_char_boundary(from) { from += 1 }
                let head = &src[from..start];
                let head = head.trim_end();
                let logged = LOGS.iter().any(|m| head.ends_with(m));
                if test_depth.is_none() && !logged && korean(&text) {
                    out.push(text);
                }
            } else {
                i += src[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
        out
    }

    #[test]
    fn placeholders_and_plurals_are_filled() {
        assert_eq!(fill("{a}와 {b} {c}", &[("a", "x"), ("b", "y")]), "x와 y {c}");
        assert_eq!(fill("{\"json\": 1}", &[]), "{\"json\": 1}");
        assert_eq!(matches("작업 {n}개 ({size})", "작업 3개 (2MB)"), Some(vec![("n", "3"), ("size", "2MB")]));
        assert_eq!(matches("작업 {n}개", "작업 3개 남음"), None);
        assert_eq!(matches("{what} 없음", "파일 없음"), Some(vec![("what", "파일")]));
        assert_eq!(fmt::number(1234567), "1,234,567");
        assert_eq!(fmt::number(999), "999");
        assert_eq!(fmt::bytes(3 * 1024 * 1024), "3MB");
        assert_eq!(fmt::percent(0.545), "54.5%");
    }

    /// What pado-board and pado-core write for an agent or a card, as they write it today, comes
    /// out with no Korean left but the user's own words.
    #[test]
    fn what_the_shared_crates_write_reads_in_english() {
        use pado_board::{Item, rules};
        choose(Choice::En);
        let item = Item { id: "a1".into(), title: "Fix login".into(), goal: "Fix the login".into(), output: "a line".into(), files: vec!["src".into()], tests: true, manual: "looks right".into(), after: vec!["b".into()], ..Default::default() };
        let before = Item { id: "b".into(), title: "Earlier".into(), ..Default::default() };
        let board = pado_board::Board { commit: true, items: vec![item.clone(), before], ..Default::default() };
        let brief = rules::brief(&item, &board, &rules::Bundle { progress: &["did x".into()], commits: &["abc fix".into()], test_command: None, code: "" }, &Default::default());
        let english = core_lines(&brief);
        assert!(!korean(&english), "{english}");
        assert!(english.starts_with("[Pado Work Board a1] Fix login") && english.contains("`Result: `") && english.contains("the project's tests pass (Pado runs them) / the user checks: looks right"), "{english}");

        let flow = pado_board::Flow::default();
        let long = rules::Reply::Done("x".repeat(flow.result_limit as usize + 1));
        for verdict in [
            rules::judge(&item, Some(&long), &rules::Tests::None, &[], &flow, &[]),
            rules::judge(&item, Some(&rules::Reply::Done("ok".into())), &rules::Tests::Fail { command: "npm test".into(), output: String::new() }, &[], &flow, &[]),
            rules::judge(&Item { bounces: 9, ..item.clone() }, Some(&rules::Reply::Done("ok".into())), &rules::Tests::Fail { command: "npm test".into(), output: String::new() }, &[], &flow, &[]),
            rules::judge(&item, Some(&rules::Reply::Done("ok".into())), &rules::Tests::None, &[], &flow, &[]),
            rules::judge(&Item { tests: false, ..item.clone() }, Some(&rules::Reply::Done("ok".into())), &rules::Tests::None, &["위험: x".into()], &flow, &[]),
        ] {
            let text = format!("{verdict:?}");
            let lines: Vec<String> = match verdict {
                rules::Verdict::Bounce { text, checked, .. } => vec![text, checked],
                rules::Verdict::Blocked { reason, .. } => vec![reason],
                rules::Verdict::Review { checked, reason, .. } => vec![checked, reason],
                _ => vec![],
            };
            for line in lines {
                let english = core(&line);
                assert!(!korean(&english), "{text}\n→ {english}");
            }
        }

        let notice = pado_core::filenotify::preamble(&[pado_core::filenotify::Notice { path: "src/a.rs".into(), by: "t".into(), lines: vec![(3, 5)] }]);
        let english = core_lines(&notice);
        assert!(!korean(&english), "{english}");
        let mut ring = pado_core::activity::ActivityRing::default();
        ring.record_edit(1, "src/b.rs", &[(1, 2)]);
        ring.record_command(1, "npm test", Some(1), "FAIL");
        let place = pado_core::activity::Place { path: "src/a.rs".into(), line: 7, selection: Some((7, 9)) };
        let block = pado_core::activity::build_context_block(&ring, 2, Some(&place), &[pado_core::activity::Diagnostic { line: 7, message: "mismatched types".into() }]);
        let english = core_lines(&block);
        assert!(!korean(&english), "{english}");
        assert!(english.starts_with("[Pado recent context:") && english.ends_with("[/Pado recent context]"), "{english}");
        choose(Choice::Ko);
        assert_eq!(core_lines(&block), block);
    }

    #[test]
    fn the_language_switches_without_a_restart() {
        choose(Choice::En);
        assert_eq!(t("common.cancel"), "Cancel");
        assert_eq!(tf("time.minutes_ago", &[("n", "1")]), "1m ago");
        assert_eq!(tf_plural("common.files", 1, &[]), "1 file");
        assert_eq!(tr!("common.files", n = 2), "2 files");
        assert_eq!(fmt::ago(7200), "2h ago");
        assert_eq!(fmt::date(11, 19), "Nov 19");
        choose(Choice::Ko);
        assert_eq!(t("common.cancel"), "취소");
        assert_eq!(fmt::ago(30), "방금");
        assert_eq!(fmt::date(11, 19), "11월 19일");
        assert_eq!(Choice::parse("en"), Choice::En);
        assert_eq!(Choice::parse("anything"), Choice::Auto);
    }
}
