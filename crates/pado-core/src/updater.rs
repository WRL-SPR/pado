//! Pado's own updates (docs/updates.md): a release on GitHub carries `latest.json`, the new
//! version and where its MSI is with the MSI's SHA-256, and `latest.json.minisig`, minisign's
//! signature of it by the key whose public half is [`PUBLIC_KEY`]. Nothing is taken that the key
//! didn't sign, nothing is installed whose bytes don't match the signed hash, and nothing is fetched
//! at all in offline mode (`crate::net`).
//!
//! What is here decides without connecting: which addresses to ask, whether an answer is signed
//! and sound, whether it is newer, whether a check is due, whether a downloaded file is the one
//! signed for, and how the installer is started. The shell does the asking, through
//! [`crate::net::allow`] first, and asks the user before anything is downloaded.
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// On (the default): a check when Pado starts, at most once a day. Off: only when asked.
pub const CHECK_KEY: &str = "pado.update.check";
/// `stable` (the default) or `prerelease`: whether release candidates are offered too.
pub const CHANNEL_KEY: &str = "pado.update.channel";
/// When the last check was, in milliseconds (state.json).
pub const LAST_CHECK_KEY: &str = "update.lastCheck";
/// The public half of the key releases are signed with: the second line of `minisign.pub`. Empty
/// until the maintainers make the key (docs/updates.md); then no check is made.
pub const PUBLIC_KEY: &str = "";
/// Where releases are.
pub const REPO: &str = "WRL-SPR/pado";
/// Where GitHub sends a release's downloads: the only hosts an MSI is taken from.
pub const HOSTS: &[&str] = &["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
/// The longest `latest.json`, its signature and the list of releases taken.
pub const MANIFEST_MAX: u64 = 64 << 10;
pub const LIST_MAX: u64 = 4 << 20;
/// An MSI larger than this is not downloaded.
pub const MSI_MAX: u64 = 128 << 20;
/// How long a check counts for, so Pado asks at most once a day.
pub const DAY_MS: u64 = 24 * 3600 * 1000;

/// The version running now: every crate takes the workspace's.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Channel {
    #[default]
    Stable,
    Prerelease,
}

impl Channel {
    pub fn parse(text: &str) -> Self {
        if text == "prerelease" { Channel::Prerelease } else { Channel::Stable }
    }
}

/// The update settings, from `settings.json` in the data folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub check: bool,
    pub channel: Channel,
}

impl Settings {
    pub fn load(data: &Path) -> Self {
        let settings: serde_json::Value = std::fs::read_to_string(data.join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Settings { check: settings[CHECK_KEY].as_bool().unwrap_or(true), channel: Channel::parse(settings[CHANNEL_KEY].as_str().unwrap_or("")) }
    }
}

/// Whether a check on its own (not asked for) is due: on, not offline, and none within a day.
/// A build without a key ([`Source::signed`]) makes none either way.
pub fn due(settings: Settings, offline: bool, last_ms: Option<u64>, now_ms: u64) -> bool {
    settings.check && !offline && last_ms.is_none_or(|last| now_ms.saturating_sub(last) >= DAY_MS || last > now_ms)
}

/// What a release says of itself, once its signature is checked ([`Source::verify`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub pub_date: String,
    #[serde(default)]
    pub notes_ko: String,
    #[serde(default)]
    pub notes_en: String,
    pub msi_url: String,
    pub sha256: String,
    pub size: u64,
}

impl Manifest {
    /// The first characters of the hash, for the question asked before downloading.
    pub fn short_hash(&self) -> &str {
        &self.sha256[..16]
    }

    /// Whether it is newer than `current` and on the channel: a release candidate only on
    /// `prerelease`. An older or equal version is never offered (no downgrade by a replayed file).
    pub fn newer_than(&self, current: &str, channel: Channel) -> bool {
        let (Some(new), Some(now)) = (Version::parse(&self.version), Version::parse(current)) else { return false };
        new > now && (new.pre.is_empty() || channel == Channel::Prerelease)
    }

    /// Where the MSI is kept while it is checked and installed: a folder of its own under the
    /// system's temporary folder, never Pado's data folder.
    pub fn download_path(&self) -> PathBuf {
        download_dir().join(format!("Pado-{}-x64.msi", self.version))
    }
}

/// A SemVer 2.0 version as releases are tagged (`1.0.1`, `1.1.0-rc.2`), ordered as SemVer orders
/// them; build metadata is not taken.
#[derive(Debug, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let (core, pre) = text.split_once('-').map_or((text, None), |(c, p)| (c, Some(p)));
        let numbers: Vec<u64> = core.split('.').map(|n| n.parse().ok().filter(|_| n.len() == 1 || !n.starts_with('0'))).collect::<Option<_>>()?;
        let pre: Vec<String> = pre.map_or(Some(Vec::new()), |p| p.split('.').map(|id| Some(id.to_string()).filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))).collect())?;
        Some(Version { core: numbers.try_into().ok()?, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        // A release candidate comes before its release; identifiers compare as numbers when both are.
        let pre = match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => self.pre.iter().zip(&other.pre).map(|(a, b)| match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                _ => a.cmp(b),
            }).find(|o| o.is_ne()).unwrap_or(self.pre.len().cmp(&other.pre.len())),
        };
        self.core.cmp(&other.core).then(pre)
    }
}

/// `%TEMP%\pado-update`.
pub fn download_dir() -> PathBuf {
    std::env::temp_dir().join("pado-update")
}

/// Where releases are asked for and which key and hosts are trusted. [`Source::github`] in the
/// app; a test puts a server on this computer in its place.
#[derive(Clone, Debug)]
pub struct Source {
    /// The repository's page: `https://github.com/WRL-SPR/pado`.
    pub base: String,
    /// The repository in GitHub's API: `https://api.github.com/repos/WRL-SPR/pado`.
    pub api: String,
    pub key: String,
    /// Hosts an MSI (and a redirect on the way to one) may come from.
    pub hosts: Vec<String>,
    /// Plain http is taken only from a test's own server.
    pub https: bool,
}

impl Source {
    pub fn github() -> Self {
        Source { base: format!("https://github.com/{REPO}"), api: format!("https://api.github.com/repos/{REPO}"), key: PUBLIC_KEY.into(), hosts: HOSTS.iter().map(|h| h.to_string()).collect(), https: true }
    }

    /// Whether the build has a key to check releases with: without one no check is made.
    pub fn signed(&self) -> bool {
        !self.key.trim().is_empty()
    }

    /// The newest stable release's manifest, at the address GitHub keeps for it.
    pub fn stable_manifest(&self) -> String {
        format!("{}/releases/latest/download/latest.json", self.base)
    }

    /// The releases newest first, release candidates among them: for the `prerelease` channel.
    pub fn release_list(&self) -> String {
        format!("{}/releases?per_page=10", self.api)
    }

    /// The manifest of the newest release in the list ([`Self::release_list`]) that has one.
    pub fn listed_manifest(&self, list: &[u8]) -> Result<String, String> {
        let list: Vec<serde_json::Value> = serde_json::from_slice(list).map_err(|_| "릴리스 목록을 읽지 못했어요".to_string())?;
        let tag = list
            .iter()
            .filter(|r| !r["draft"].as_bool().unwrap_or(false))
            .filter(|r| r["assets"].as_array().is_some_and(|a| a.iter().any(|a| a["name"] == "latest.json")))
            .filter_map(|r| r["tag_name"].as_str())
            .find(|t| t.starts_with('v') && Version::parse(&t[1..]).is_some())
            .ok_or("업데이트가 담긴 릴리스가 없어요")?;
        Ok(format!("{}/releases/download/{tag}/latest.json", self.base))
    }

    /// Whether an address may be fetched for an update: https (http only for a test's server) to
    /// one of [`Self::hosts`].
    pub fn url_ok(&self, url: &str) -> bool {
        let scheme_ok = url.starts_with("https://") || (!self.https && url.starts_with("http://"));
        let host = crate::url::host_of(url);
        scheme_ok && !host.is_empty() && self.hosts.iter().any(|h| *h == host)
    }

    /// Checks `latest.json` against its signature, then that what it says is sound: a version,
    /// an MSI address Pado would fetch, a SHA-256, a size within [`MSI_MAX`]. Only then is it
    /// read at all.
    pub fn verify(&self, json: &[u8], signature: &str) -> Result<Manifest, String> {
        if !self.signed() {
            return Err("이 빌드에는 업데이트 서명 키가 없어요".into());
        }
        let key = minisign_verify::PublicKey::from_base64(self.key.trim()).map_err(|_| "업데이트 서명 키를 읽지 못했어요".to_string())?;
        let signature = minisign_verify::Signature::decode(signature).map_err(|_| "업데이트 서명을 읽지 못했어요".to_string())?;
        key.verify(json, &signature, false).map_err(|_| "업데이트 서명이 맞지 않아요. 아무것도 받지 않았어요".to_string())?;
        let manifest: Manifest = serde_json::from_slice(json).map_err(|_| "업데이트 정보를 읽지 못했어요".to_string())?;
        let hex = manifest.sha256.len() == 64 && manifest.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        if Version::parse(&manifest.version).is_none() || !hex || manifest.size == 0 || manifest.size > MSI_MAX {
            return Err("업데이트 정보가 올바르지 않아요".into());
        }
        self.msi_ok(&manifest)?;
        Ok(manifest)
    }

    /// Whether the MSI a manifest names may be fetched: one of this repository's release files,
    /// on a trusted host, within [`MSI_MAX`].
    pub fn msi_ok(&self, manifest: &Manifest) -> Result<(), String> {
        // This repository's own release downloads, not merely a GitHub address.
        let own = manifest.msi_url.starts_with(&format!("{}/releases/download/", self.base)) && !manifest.msi_url.contains("/../");
        if !own || !self.url_ok(&manifest.msi_url) || manifest.size > MSI_MAX {
            return Err("업데이트 파일 주소가 GitHub이 아니에요".into());
        }
        Ok(())
    }
}

/// Said of a download that isn't the file the manifest signed for.
pub const NOT_SIGNED_FILE: &str = "받은 파일이 서명된 것과 달라요(SHA-256이 맞지 않아요). 설치하지 않았어요";

/// Bytes' SHA-256, in lower-case hex.
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A file's SHA-256, in lower-case hex.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether the downloaded file is the one the manifest signed for, by size and SHA-256. One that
/// isn't is deleted.
pub fn check_download(path: &Path, manifest: &Manifest) -> Result<(), String> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let hash = sha256_file(path).unwrap_or_default();
    if size != manifest.size || hash != manifest.sha256 {
        let _ = std::fs::remove_file(path);
        return Err(NOT_SIGNED_FILE.into());
    }
    Ok(())
}

/// The installer's command for a checked MSI: Windows Installer with its progress shown and no
/// restart, a log beside the file. Started after the check and only then; Pado quits so its files
/// can be replaced. The installer touches the program's folder only, never the data folder. Windows'
/// own msiexec, by its full path.
pub fn install_command(msi: &Path) -> (String, Vec<String>) {
    let log = msi.with_file_name("install.log");
    (crate::lspinstall::system_program("msiexec.exe"), vec!["/i".into(), msi.to_string_lossy().into_owned(), "/passive".into(), "/norestart".into(), "/l*v".into(), log.to_string_lossy().into_owned()])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key and its signer for the tests; the app's key is never used here.
    pub(crate) fn keys() -> (String, minisign::SecretKey) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        (pair.pk.to_base64(), pair.sk)
    }

    pub(crate) fn sign(sk: &minisign::SecretKey, data: &[u8]) -> String {
        minisign::sign(None, sk, std::io::Cursor::new(data), Some("pado"), None).unwrap().into_string()
    }

    fn source(key: &str) -> Source {
        Source { key: key.into(), ..Source::github() }
    }

    fn manifest_json(version: &str, url: &str) -> Vec<u8> {
        serde_json::json!({"version": version, "pub_date": "2026-12-01T00:00:00Z", "notes_ko": "고침", "notes_en": "Fixes", "msi_url": url, "sha256": "ab".repeat(32), "size": 1000}).to_string().into_bytes()
    }

    #[test]
    fn only_a_signed_sound_manifest_is_taken() {
        let (key, sk) = keys();
        let src = source(&key);
        let json = manifest_json("1.0.1", "https://github.com/WRL-SPR/pado/releases/download/v1.0.1/Pado-1.0.1-x64.msi");
        let m = src.verify(&json, &sign(&sk, &json)).unwrap();
        assert_eq!((m.version.as_str(), m.size, m.short_hash()), ("1.0.1", 1000, "abababababababab"));
        // One byte changed, or signed by another key: refused.
        let mut changed = json.clone();
        changed[12] ^= 1;
        assert!(src.verify(&changed, &sign(&sk, &json)).unwrap_err().contains("서명이 맞지 않아요"));
        let (_, other) = keys();
        assert!(src.verify(&json, &sign(&other, &json)).unwrap_err().contains("서명이 맞지 않아요"));
        assert!(src.verify(&json, "not a signature").is_err());
        // No key in the build: nothing is trusted.
        assert!(source("").verify(&json, &sign(&sk, &json)).unwrap_err().contains("키가 없어요"));
        // Signed, but pointing elsewhere or unsound.
        for (version, url) in [("1.0.1", "http://github.com/x.msi"), ("1.0.1", "https://evil.com/x.msi"), ("1.0.1", "https://github.com.evil.com/x.msi"), ("1.0.1", "https://github.com/someone/else/releases/download/v1/x.msi"), ("1.0.1", "https://github.com/WRL-SPR/pado/releases/download/../../../x/y.msi"), ("one", "https://github.com/x.msi")] {
            let json = manifest_json(version, url);
            assert!(src.verify(&json, &sign(&sk, &json)).is_err(), "{version} {url}");
        }
        let big = serde_json::json!({"version": "1.0.1", "msi_url": "https://github.com/x.msi", "sha256": "ab".repeat(32), "size": MSI_MAX + 1}).to_string().into_bytes();
        assert!(src.verify(&big, &sign(&sk, &big)).is_err());
        let short = serde_json::json!({"version": "1.0.1", "msi_url": "https://github.com/x.msi", "sha256": "abc", "size": 10}).to_string().into_bytes();
        assert!(src.verify(&short, &sign(&sk, &short)).is_err());
    }

    /// What release.yml publishes: latest.json as its PowerShell writes it, signed by the
    /// minisign tool itself (0.12) with a key made for this test.
    #[test]
    fn a_manifest_signed_by_the_minisign_tool_is_taken() {
        let src = source("RWR56mj9XB5aHbCot1cSNOqMxagWzDGHt3JMqMGfbsvWyYgw9P3aGyf7");
        let json = r#"{"version":"9.9.9","pub_date":"2026-11-20T01:27:01Z","notes_ko":"- 고침 하나","notes_en":"- 고침 하나","msi_url":"https://github.com/WRL-SPR/pado/releases/download/v9.9.9/Pado-9.9.9-x64.msi","sha256":"a48742653620d8aeee06f9aef53889980ead41a44aeb11c5b0996dfc4fbc127b","size":200}"#;
        let signature = "untrusted comment: signature from minisign secret key\nRUR56mj9XB5aHY6bgDtD39Dkx8mx7GAqJj+qBDJ/NeUnS3DyJwSk6/x3k5klbV7VZHuCr/Flzz4HJAMXGp8wWzg97Tqg9weXlgA=\ntrusted comment: pado 9.9.9\nv5STQhSh+2kzc3aJfLW6vl/2RlCbc4gi1st6ODX7SohbJp131JXXDY6Hz8Ag6KN6ALXE+vMNTZ6oeXSYU7OuDA==\n";
        let m = src.verify(json.as_bytes(), signature).unwrap();
        assert_eq!((m.version.as_str(), m.size, m.notes_ko.as_str()), ("9.9.9", 200, "- 고침 하나"));
        assert!(src.verify(json.replace("9.9.9", "9.9.10").as_bytes(), signature).is_err());
    }

    #[test]
    fn only_a_newer_version_on_the_channel_is_offered() {
        let m = |v: &str| Manifest { version: v.into(), pub_date: String::new(), notes_ko: String::new(), notes_en: String::new(), msi_url: String::new(), sha256: String::new(), size: 1 };
        assert!(m("1.0.1").newer_than("1.0.0", Channel::Stable));
        assert!(!m("1.0.0").newer_than("1.0.0", Channel::Stable));
        assert!(!m("0.9.9").newer_than("1.0.0", Channel::Prerelease));
        assert!(!m("1.1.0-rc.1").newer_than("1.0.0", Channel::Stable));
        assert!(m("1.1.0-rc.1").newer_than("1.0.0", Channel::Prerelease));
        assert!(m("1.0.0").newer_than("1.0.0-rc.2", Channel::Stable));
        assert!(!m("x").newer_than("1.0.0", Channel::Prerelease) && !m("1.0").newer_than("0.9.0", Channel::Stable) && !m("01.0.0").newer_than("0.9.0", Channel::Stable));
        assert!(m("1.0.0-rc.10").newer_than("1.0.0-rc.9", Channel::Prerelease) && m("1.0.0-rc.1").newer_than("1.0.0-beta", Channel::Prerelease) && m("1.0.0-rc.1.1").newer_than("1.0.0-rc.1", Channel::Prerelease));
        assert!(m("1.10.0").newer_than("1.9.9", Channel::Stable));
    }

    #[test]
    fn a_check_is_due_once_a_day_when_on_and_online() {
        let on = Settings { check: true, channel: Channel::Stable };
        let off = Settings { check: false, ..on };
        let now = 10 * DAY_MS;
        assert!(due(on, false, None, now) && due(on, false, Some(now - DAY_MS), now) && due(on, false, Some(now + 5), now));
        assert!(!due(on, false, Some(now - 1000), now) && !due(off, false, None, now) && !due(on, true, None, now));
    }

    #[test]
    fn settings_default_to_on_and_stable() {
        let dir = std::env::temp_dir().join(format!("pado-updater-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("settings.json"));
        assert_eq!(Settings::load(&dir), Settings { check: true, channel: Channel::Stable });
        std::fs::write(dir.join("settings.json"), r#"{"pado.update.check": false, "pado.update.channel": "prerelease"}"#).unwrap();
        assert_eq!(Settings::load(&dir), Settings { check: false, channel: Channel::Prerelease });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_prerelease_channel_takes_the_newest_release_with_a_manifest() {
        let src = Source::github();
        let list = serde_json::json!([
            {"tag_name": "v1.2.0-rc.1", "draft": true, "assets": [{"name": "latest.json"}]},
            {"tag_name": "v1.1.0-rc.2", "assets": [{"name": "Pado-1.1.0-rc.2-x64.msi"}]},
            {"tag_name": "v1.1.0-rc.1", "assets": [{"name": "latest.json"}]},
            {"tag_name": "v1.0.0", "assets": [{"name": "latest.json"}]},
        ]);
        assert_eq!(src.listed_manifest(list.to_string().as_bytes()).unwrap(), "https://github.com/WRL-SPR/pado/releases/download/v1.1.0-rc.1/latest.json");
        assert!(src.listed_manifest(b"[{\"tag_name\": \"../x\", \"assets\": [{\"name\": \"latest.json\"}]}]").is_err());
        assert_eq!(src.stable_manifest(), "https://github.com/WRL-SPR/pado/releases/latest/download/latest.json");
    }

    #[test]
    fn a_download_that_is_not_the_signed_file_is_deleted() {
        let dir = std::env::temp_dir().join(format!("pado-updater-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Pado-1.0.1-x64.msi");
        std::fs::write(&file, b"msi bytes").unwrap();
        let sha = sha256_file(&file).unwrap();
        let m = Manifest { version: "1.0.1".into(), pub_date: String::new(), notes_ko: String::new(), notes_en: String::new(), msi_url: String::new(), sha256: sha.clone(), size: 9 };
        assert!(check_download(&file, &m).is_ok());
        assert!(check_download(&file, &Manifest { sha256: "00".repeat(32), ..m.clone() }).is_err());
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_installer_runs_from_the_temporary_folder_and_never_names_the_data_folder() {
        let m = Manifest { version: "1.0.1".into(), pub_date: String::new(), notes_ko: String::new(), notes_en: String::new(), msi_url: String::new(), sha256: String::new(), size: 1 };
        let msi = m.download_path();
        assert!(msi.starts_with(std::env::temp_dir()) && msi.ends_with("pado-update/Pado-1.0.1-x64.msi"));
        let (program, args) = install_command(&msi);
        assert_eq!(program, crate::lspinstall::system_program("msiexec.exe"));
        #[cfg(windows)]
        assert!(Path::new(&program).is_absolute() && program.to_ascii_lowercase().ends_with(r"\system32\msiexec.exe"), "{program}");
        assert_eq!(args[..4], ["/i".to_string(), msi.to_string_lossy().into_owned(), "/passive".into(), "/norestart".into()]);
        assert!(args.iter().all(|a| !a.contains("dev.pado.app")));
    }
}
