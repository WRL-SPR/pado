//! Pado's own updates, as the window does them (docs/updates.md): a check in the background a
//! little after the window is up (at most once a day, never in offline mode), a badge in the status
//! bar when a newer release is signed, the MSI downloaded only once the user says so and checked
//! against the signed hash, and the installer started only once the user says so again. What is
//! trusted and why is `pado_core::updater`; this file asks GitHub, through `pado_core::net` first.
use crate::i18n;
use pado_core::updater::{self, Manifest, Settings, Source};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

/// How long after the window is up the check on its own waits, so it never slows the start.
pub const START_DELAY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// Asked by hand, and nothing newer.
    Latest,
    Available(Manifest),
    Downloading(Manifest),
    /// Downloaded and checked: the installer can start.
    Ready(Manifest, PathBuf),
    Failed(String),
}

enum Done {
    Checked(Result<Option<Manifest>, String>),
    Downloaded(Result<PathBuf, String>),
}

#[derive(Default)]
pub struct Updater {
    pub state: State,
    rx: Option<Receiver<Done>>,
}

impl Updater {
    /// The check on its own: after [`START_DELAY`], on a thread of its own, only when due
    /// (`pado_core::updater::due`). Nothing is said when it finds nothing or fails.
    pub fn start(&mut self, data: &Path) {
        let (tx, rx) = mpsc::channel();
        let data = data.to_path_buf();
        std::thread::spawn(move || {
            std::thread::sleep(START_DELAY);
            let host = pado_core::DirHost(data.clone());
            let settings = Settings::load(&data);
            let last = pado_core::appstate::load(&host).get(updater::LAST_CHECK_KEY).and_then(|v| v.as_u64());
            let source = Source::github();
            if !source.signed() || !updater::due(settings, pado_core::net::offline(), last, now_ms()) {
                return;
            }
            let found = check(&source, settings, updater::current());
            if found.is_ok() {
                let _ = pado_core::appstate::set(&host, updater::LAST_CHECK_KEY.into(), now_ms().into());
            }
            // A failure on its own (no connection, GitHub busy) is not shown: the next start tries again.
            let _ = tx.send(Done::Checked(found.map_err(|_| String::new())));
        });
        self.rx = Some(rx);
    }

    /// A check the user asked for (settings): made now, its outcome shown either way.
    pub fn check_now(&mut self, data: &Path) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let data = data.to_path_buf();
        self.state = State::Checking;
        std::thread::spawn(move || {
            let found = check(&Source::github(), Settings::load(&data), updater::current());
            if found.is_ok() {
                let _ = pado_core::appstate::set(&pado_core::DirHost(data), updater::LAST_CHECK_KEY.into(), now_ms().into());
            }
            let _ = tx.send(Done::Checked(found));
        });
        self.rx = Some(rx);
    }

    /// Downloads and checks the release found, once the user said yes.
    pub fn download(&mut self) {
        let State::Available(manifest) = self.state.clone() else { return };
        let (tx, rx) = mpsc::channel();
        self.state = State::Downloading(manifest.clone());
        std::thread::spawn(move || {
            let path = manifest.download_path();
            let done = download(&Source::github(), &manifest, &path);
            let _ = tx.send(Done::Downloaded(done));
        });
        self.rx = Some(rx);
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking | State::Downloading(_))
    }

    /// Takes in a check or a download that finished. True when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let done = match rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                // The check on its own ended without one being due.
                return false;
            }
        };
        self.rx = None;
        self.state = match done {
            Done::Checked(Ok(Some(manifest))) => State::Available(manifest),
            Done::Checked(Ok(None)) => if self.state == State::Checking { State::Latest } else { State::Idle },
            Done::Checked(Err(why)) => if self.state == State::Checking { State::Failed(why) } else { State::Idle },
            Done::Downloaded(Ok(path)) => match &self.state {
                State::Downloading(m) => State::Ready(m.clone(), path),
                _ => State::Idle,
            },
            Done::Downloaded(Err(why)) => State::Failed(why),
        };
        true
    }

    /// What the release found says, in the screen's language.
    pub fn notes(manifest: &Manifest) -> &str {
        if i18n::lang() == i18n::Lang::Ko || manifest.notes_en.is_empty() { &manifest.notes_ko } else { &manifest.notes_en }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The offline gate (pado_core::net), in the screen's words.
fn gate(url: &str) -> Result<(), String> {
    pado_core::net::allow(url).map_err(|b| i18n::core(&b.to_string()).into_owned())
}

/// A client that follows a redirect only to an address the source trusts and the gate lets
/// through: GitHub sends a release's files on to its download host.
fn client(source: &Source, timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    let trusted = source.clone();
    reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let ok = trusted.url_ok(attempt.url().as_str()) && pado_core::net::allow(attempt.url().as_str()).is_ok();
            if ok && attempt.previous().len() <= 4 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| i18n::t("work.fetch.no_client").to_string())
}

/// A small answer read whole, never more than `most` bytes.
fn get(client: &reqwest::blocking::Client, url: &str, most: u64) -> Result<Vec<u8>, String> {
    gate(url)?;
    let response = client.get(url).header("Accept", "application/octet-stream, application/json").send().map_err(|e| i18n::tr!("work.fetch.failed", e = e))?;
    if !response.status().is_success() {
        return Err(i18n::tr!("work.fetch.failed_status", status = response.status()));
    }
    let mut bytes = Vec::new();
    response.take(most + 1).read_to_end(&mut bytes).map_err(|e| i18n::tr!("work.fetch.cut", e = e))?;
    if bytes.len() as u64 > most {
        return Err(i18n::t("work.fetch.too_big").into());
    }
    Ok(bytes)
}

/// Asks for the newest release on the channel and checks it: its manifest and signature, then
/// whether it is newer than `current`. Offline, nothing is asked.
pub fn check(source: &Source, settings: Settings, current: &str) -> Result<Option<Manifest>, String> {
    if pado_core::net::offline() {
        return Err(i18n::t("update.offline").into());
    }
    if !source.signed() {
        return Err(i18n::core(&source.verify(b"", "").unwrap_err()).into_owned());
    }
    let client = client(source, Duration::from_secs(30))?;
    let manifest_url = match settings.channel {
        updater::Channel::Stable => source.stable_manifest(),
        updater::Channel::Prerelease => source.listed_manifest(&get(&client, &source.release_list(), updater::LIST_MAX)?).map_err(|e| i18n::core(&e).into_owned())?,
    };
    let json = get(&client, &manifest_url, updater::MANIFEST_MAX)?;
    let signature = get(&client, &format!("{manifest_url}.minisig"), updater::MANIFEST_MAX)?;
    let manifest = source.verify(&json, &String::from_utf8_lossy(&signature)).map_err(|e| i18n::core(&e).into_owned())?;
    Ok(manifest.newer_than(current, settings.channel).then_some(manifest))
}

/// Downloads the MSI to `path`, never more than the signed size, and checks it against the signed
/// SHA-256. A file that isn't the signed one is not kept.
pub fn download(source: &Source, manifest: &Manifest, path: &Path) -> Result<PathBuf, String> {
    // Signed once already; checked again here so no other address is ever fetched.
    source.msi_ok(manifest).map_err(|e| i18n::core(&e).into_owned())?;
    gate(&manifest.msi_url)?;
    let client = client(source, Duration::from_secs(600))?;
    let response = client.get(&manifest.msi_url).send().map_err(|e| i18n::tr!("work.fetch.failed", e = e))?;
    if !response.status().is_success() {
        return Err(i18n::tr!("work.fetch.failed_status", status = response.status()));
    }
    if response.content_length().is_some_and(|n| n != manifest.size) {
        return Err(i18n::core(updater::NOT_SIGNED_FILE).into_owned());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let partial = path.with_extension("part");
    let written = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut response.take(manifest.size + 1), &mut file).map_err(|e| i18n::tr!("work.fetch.cut", e = e))?;
        file.flush().map_err(|e| e.to_string())?;
        if copied > manifest.size {
            return Err(i18n::t("work.fetch.too_big").into());
        }
        Ok(())
    })();
    if let Err(why) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(why);
    }
    updater::check_download(&partial, manifest).map_err(|e| i18n::core(&e).into_owned())?;
    let _ = std::fs::remove_file(path);
    std::fs::rename(&partial, path).map_err(|e| e.to_string())?;
    Ok(path.to_path_buf())
}

/// Starts the installer for a checked MSI, on its own: the caller quits Pado next so its files
/// can be replaced. Checked once more first, in case the file changed while it waited.
pub fn install(manifest: &Manifest, msi: &Path) -> Result<(), String> {
    updater::check_download(msi, manifest).map_err(|e| i18n::core(&e).into_owned())?;
    let (program, args) = updater::install_command(msi);
    std::process::Command::new(program).args(args).spawn().map(|_| ()).map_err(|e| i18n::tr!("update.install.failed", e = e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Routes = Arc<std::sync::Mutex<HashMap<String, (String, Vec<u8>)>>>;

    /// A release server on this computer: answers by path ("302 <where>" redirects), counts
    /// every request. The routes can be filled in once its address is known.
    fn server(routes: Routes) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let route = routes.lock().unwrap().get(&path).cloned();
                let reply = match route {
                    Some((status, _)) if status.starts_with("302 ") => format!("HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", &status[4..]).into_bytes(),
                    Some((status, body)) => [format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes(), body].concat(),
                    None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                };
                let _ = stream.write_all(&reply);
            }
        });
        (format!("http://{address}"), count)
    }

    fn keys() -> (String, minisign::SecretKey) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        (pair.pk.to_base64(), pair.sk)
    }

    fn sign(sk: &minisign::SecretKey, data: &[u8]) -> Vec<u8> {
        minisign::sign(None, sk, std::io::Cursor::new(data), Some("pado"), None).unwrap().into_string().into_bytes()
    }

    struct Release {
        source: Source,
        count: Arc<AtomicUsize>,
        msi: Vec<u8>,
    }

    /// A fake GitHub on this computer holding release 9.0.0: `latest/download` redirects to the
    /// release's own `latest.json` as GitHub does. `tamper` changes what is served after signing.
    fn release(tamper: impl FnOnce(&mut Vec<u8>, &mut Vec<u8>, &mut Vec<u8>)) -> Release {
        let (key, sk) = keys();
        let routes = Routes::default();
        let (base, count) = server(routes.clone());
        let repo = format!("{base}/WRL-SPR/pado");
        let mut msi = b"a stand-in for Pado-9.0.0-x64.msi".repeat(100);
        let sha = updater::sha256(&msi);
        let mut manifest = serde_json::json!({"version": "9.0.0", "pub_date": "2026-12-01T00:00:00Z", "notes_ko": "고침", "notes_en": "Fixes", "msi_url": format!("{repo}/releases/download/v9.0.0/Pado-9.0.0-x64.msi"), "sha256": sha, "size": msi.len()}).to_string().into_bytes();
        let mut signature = sign(&sk, &manifest);
        tamper(&mut manifest, &mut signature, &mut msi);
        {
            let mut r = routes.lock().unwrap();
            r.insert("/WRL-SPR/pado/releases/latest/download/latest.json".to_string(), (format!("302 {repo}/releases/download/v9.0.0/latest.json"), vec![]));
            r.insert("/WRL-SPR/pado/releases/latest/download/latest.json.minisig".to_string(), (format!("302 {repo}/releases/download/v9.0.0/latest.json.minisig"), vec![]));
            r.insert("/WRL-SPR/pado/releases/download/v9.0.0/latest.json".to_string(), ("200 OK".into(), manifest));
            r.insert("/WRL-SPR/pado/releases/download/v9.0.0/latest.json.minisig".to_string(), ("200 OK".into(), signature));
            r.insert("/WRL-SPR/pado/releases/download/v9.0.0/Pado-9.0.0-x64.msi".to_string(), ("200 OK".into(), msi.clone()));
            r.insert("/api/releases?per_page=10".to_string(), ("200 OK".into(), serde_json::json!([{"tag_name": "v9.0.0", "assets": [{"name": "latest.json"}]}]).to_string().into_bytes()));
        }
        let source = Source { base: repo, api: format!("{base}/api"), key, hosts: vec!["127.0.0.1".into()], https: false };
        Release { source, count, msi }
    }

    const ON: Settings = Settings { check: true, channel: updater::Channel::Stable };

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-update-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("Pado-9.0.0-x64.msi")
    }

    #[test]
    fn a_newer_signed_release_is_found_and_downloaded_and_checked() {
        let _one = pado_core::net::serial();
        pado_core::net::set(false, &[]);
        let r = release(|_, _, _| {});
        let found = check(&r.source, ON, "1.0.0").unwrap().expect("a newer release");
        assert_eq!(found.version, "9.0.0");
        // The manifest and its signature, each through GitHub's redirect.
        assert_eq!(r.count.load(Ordering::SeqCst), 4);
        // The same version, or a newer one already running: nothing offered.
        assert!(check(&r.source, ON, "9.0.0").unwrap().is_none());
        // The prerelease channel goes through the list of releases.
        assert!(check(&r.source, Settings { channel: updater::Channel::Prerelease, ..ON }, "1.0.0").unwrap().is_some());
        let path = temp("ok");
        let msi = download(&r.source, &found, &path).unwrap();
        assert_eq!(std::fs::read(&msi).unwrap(), r.msi);
        assert!(!path.with_extension("part").exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_manifest_whose_signature_fails_is_refused() {
        let _one = pado_core::net::serial();
        pado_core::net::set(false, &[]);
        // The manifest changed after it was signed (a newer version, an MSI elsewhere…).
        let r = release(|manifest, _, _| *manifest = String::from_utf8_lossy(manifest).replace("9.0.0\"", "9.0.1\"").into_bytes());
        let why = check(&r.source, ON, "1.0.0").unwrap_err();
        assert!(why.contains("서명이 맞지 않아요"), "{why}");
        // Signed by a key that isn't the build's.
        let r = release(|manifest, signature, _| *signature = sign(&keys().1, manifest));
        assert!(check(&r.source, ON, "1.0.0").unwrap_err().contains("서명이 맞지 않아요"));
        // No signature at all.
        let r = release(|_, signature, _| signature.clear());
        assert!(check(&r.source, ON, "1.0.0").is_err());
    }

    #[test]
    fn an_msi_whose_hash_does_not_match_is_refused_and_not_kept() {
        let _one = pado_core::net::serial();
        pado_core::net::set(false, &[]);
        // Same size, one byte different.
        let r = release(|_, _, msi| msi[0] ^= 1);
        let found = check(&r.source, ON, "1.0.0").unwrap().unwrap();
        let path = temp("bad");
        let why = download(&r.source, &found, &path).unwrap_err();
        assert!(why.contains("SHA-256"), "{why}");
        assert!(!path.exists() && !path.with_extension("part").exists());
        // Longer than signed: refused before it is all read.
        let r = release(|_, _, msi| msi.extend_from_slice(b"more"));
        let found = check(&r.source, ON, "1.0.0").unwrap().unwrap();
        assert!(download(&r.source, &found, &path).is_err() && !path.exists());
        // A file changed after it was checked is not installed.
        let r = release(|_, _, _| {});
        let found = check(&r.source, ON, "1.0.0").unwrap().unwrap();
        let msi = download(&r.source, &found, &path).unwrap();
        std::fs::write(&msi, b"changed").unwrap();
        assert!(install(&found, &msi).unwrap_err().contains("SHA-256"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn offline_nothing_is_asked() {
        let _one = pado_core::net::serial();
        let r = release(|_, _, _| {});
        // Even this computer, which offline mode still reaches, is not asked for updates.
        pado_core::net::set(true, &[]);
        let why = check(&r.source, ON, "1.0.0").unwrap_err();
        assert_eq!(why, i18n::t("update.offline"));
        let found: Manifest = serde_json::from_value(serde_json::json!({"version": "9.0.0", "msi_url": format!("{}/releases/download/v9.0.0/Pado-9.0.0-x64.msi", r.source.base.replace("127.0.0.1", "127.0.0.2")), "sha256": "ab".repeat(32), "size": 10})).unwrap();
        let source = Source { hosts: vec!["127.0.0.2".into()], base: r.source.base.replace("127.0.0.1", "127.0.0.2"), ..r.source.clone() };
        assert!(download(&source, &found, &temp("offline")).unwrap_err().contains("오프라인 모드라"));
        assert_eq!(r.count.load(Ordering::SeqCst), 0);
        pado_core::net::set(false, &[]);
        // The check on its own is not even due.
        assert!(!updater::due(ON, true, None, now_ms()));
    }

    #[test]
    fn an_msi_from_another_host_is_never_fetched() {
        let _one = pado_core::net::serial();
        pado_core::net::set(false, &[]);
        let (elsewhere, count) = server(Arc::new(std::sync::Mutex::new(HashMap::from([("/x.msi".to_string(), ("200 OK".to_string(), b"x".to_vec()))]))));
        let r = release(|_, _, _| {});
        let found: Manifest = serde_json::from_value(serde_json::json!({"version": "9.0.0", "msi_url": format!("{}/x.msi", elsewhere.replace("127.0.0.1", "localhost")), "sha256": "ab".repeat(32), "size": 1})).unwrap();
        assert!(download(&r.source, &found, &temp("host")).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_build_without_a_key_asks_nothing() {
        let _one = pado_core::net::serial();
        pado_core::net::set(false, &[]);
        let r = release(|_, _, _| {});
        let unsigned = Source { key: String::new(), ..r.source.clone() };
        assert!(check(&unsigned, ON, "1.0.0").is_err());
        assert_eq!(r.count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_updater_reports_what_it_found() {
        let mut u = Updater::default();
        let (tx, rx) = mpsc::channel();
        let m: Manifest = serde_json::from_value(serde_json::json!({"version": "9.0.0", "msi_url": "https://github.com/x.msi", "sha256": "ab".repeat(32), "size": 1})).unwrap();
        u.state = State::Checking;
        u.rx = Some(rx);
        tx.send(Done::Checked(Ok(Some(m.clone())))).unwrap();
        assert!(u.poll() && u.state == State::Available(m.clone()));
        let (tx, rx) = mpsc::channel();
        u.state = State::Downloading(m.clone());
        u.rx = Some(rx);
        tx.send(Done::Downloaded(Err("x".into()))).unwrap();
        assert!(u.poll() && u.state == State::Failed("x".into()));
        // A check on its own that failed says nothing.
        let (tx, rx) = mpsc::channel();
        u.state = State::Idle;
        u.rx = Some(rx);
        tx.send(Done::Checked(Err(String::new()))).unwrap();
        assert!(u.poll() && u.state == State::Idle);
    }
}
