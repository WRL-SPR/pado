//! Asking Open VSX for extensions and fetching one VSIX, checked against its published SHA-256
//! before anything in it is read. What is taken from it is `pado_core::vsix`'s; this file only
//! asks Open VSX. Nothing here writes a file.
use crate::i18n;
use pado_core::vsix::{self, Listing};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

/// The longest search answer taken.
const MAX_JSON: u64 = 4 * 1024 * 1024;

/// Where Pado is told to stay off the network (`pado.network.offline`): Open VSX is not asked,
/// and only folders on this computer can be taken from.
pub const OFFLINE_KEY: &str = "pado.network.offline";

pub fn offline(data: &Path) -> bool {
    crate::theme::setting(data, OFFLINE_KEY).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Whether an address is Open VSX's own, over https.
fn open_vsx(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.host_str() == Some("open-vsx.org")
}

// NET: every request to Open VSX goes through here, so the network gate can stand in front of it.
// Only https addresses on open-vsx.org are asked; a download may be redirected to Open VSX's file
// storage over https, and is then checked against the digest Open VSX itself published.
fn get(data: &Path, url: &str, most: u64) -> Result<Vec<u8>, String> {
    if offline(data) {
        return Err(i18n::t("settings.themes.offline").into());
    }
    let url = reqwest::Url::parse(url).map_err(|_| i18n::t("skills.bad_url").to_string())?;
    if !open_vsx(&url) {
        return Err(i18n::t("skills.bad_url").into());
    }
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() == "https" && attempt.previous().len() <= 5 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| i18n::t("work.fetch.no_client").to_string())?;
    let response = client.get(url).send().map_err(|_| i18n::t("settings.themes.no_connection").to_string())?;
    if !response.status().is_success() {
        return Err(i18n::tr!("settings.themes.status", code = response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    response.take(most + 1).read_to_end(&mut bytes).map_err(|_| i18n::t("settings.themes.unreadable").to_string())?;
    if bytes.len() as u64 > most {
        return Err(i18n::t("settings.themes.too_big").into());
    }
    Ok(bytes)
}

/// Open VSX's themes and snippets that match the words; with none, the most downloaded themes.
pub fn search(data: &Path, query: &str) -> Result<Vec<Listing>, String> {
    let mut at = reqwest::Url::parse(&format!("{}/-/search", vsix::OPEN_VSX)).unwrap();
    let query: String = query.trim().chars().take(100).collect();
    {
        let mut pairs = at.query_pairs_mut();
        pairs.append_pair("size", "30");
        if query.is_empty() {
            pairs.append_pair("category", "Themes").append_pair("sortBy", "downloadCount").append_pair("sortOrder", "desc");
        } else {
            pairs.append_pair("query", &query);
        }
    }
    let answer = serde_json::from_slice(&get(data, at.as_str(), MAX_JSON)?).map_err(|_| i18n::t("settings.themes.unreadable").to_string())?;
    Ok(vsix::listings(&answer))
}

/// Fetches one extension and takes its themes and snippets. Refused when Open VSX publishes no
/// digest for it or the file is not the one it published. Nothing is written.
pub fn fetch(data: &Path, item: &Listing) -> Result<(vsix::Extracted, String), String> {
    let digest = item.sha256.as_deref().ok_or(i18n::t("settings.themes.no_digest"))?;
    let published = String::from_utf8_lossy(&get(data, digest, 4096)?).into_owned();
    let bytes = get(data, &item.download, vsix::MAX_VSIX)?;
    let sha = vsix::check_sha256(&bytes, &published)?;
    let taken = vsix::extract(&vsix::unzip(&bytes)?)?;
    // The file must be the extension that was asked for.
    if !taken.id.eq_ignore_ascii_case(&item.id) {
        return Err(i18n::tr!("settings.themes.other_id", v = taken.id));
    }
    Ok((taken, sha))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_mode_asks_nothing_and_only_open_vsx_is_asked() {
        let data = std::env::temp_dir().join(format!("pado-vsixfetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        assert!(!offline(&data));
        crate::theme::put_setting(&data, OFFLINE_KEY, serde_json::json!(true)).unwrap();
        assert!(offline(&data));
        assert_eq!(search(&data, "owl").unwrap_err(), i18n::t("settings.themes.offline"));
        crate::theme::put_setting(&data, OFFLINE_KEY, serde_json::Value::Null).unwrap();
        // Elsewhere, or plain http, is refused before any connection.
        for url in ["https://example.com/x.vsix", "http://open-vsx.org/api", "https://open-vsx.org.evil.example/x"] {
            assert_eq!(get(&data, url, 10).unwrap_err(), i18n::t("skills.bad_url"), "{url}");
        }
        let unsigned = Listing { id: "a.b".into(), name: "B".into(), description: String::new(), version: "1".into(), downloads: 0, verified: false, download: "https://open-vsx.org/x.vsix".into(), sha256: None };
        assert_eq!(fetch(&data, &unsigned).unwrap_err(), i18n::t("settings.themes.no_digest"));
        let _ = std::fs::remove_dir_all(&data);
    }
}
