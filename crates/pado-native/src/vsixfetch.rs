//! Asking Open VSX for extensions and fetching one VSIX, checked against its published SHA-256
//! before anything in it is read. What is taken from it is `pado_core::vsix`'s; this file only
//! asks Open VSX. Nothing here writes a file.
use crate::i18n;
use pado_core::vsix::{self, Listing};
use std::io::Read;
use std::time::Duration;

/// The longest search answer taken.
const MAX_JSON: u64 = 4 * 1024 * 1024;

/// Whether offline mode is on (`pado_core::net`): Open VSX is not asked, and only folders on this
/// computer can be taken from.
pub fn offline() -> bool {
    pado_core::net::offline()
}

/// Whether an address is Open VSX's own, over https.
fn open_vsx(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.host_str() == Some("open-vsx.org")
}

// Every request to Open VSX goes through here, behind offline mode's gate (pado_core::net::allow).
// Only https addresses on open-vsx.org are asked; a download may be redirected to Open VSX's file
// storage over https, and is then checked against the digest Open VSX itself published.
fn get(url: &str, most: u64) -> Result<Vec<u8>, String> {
    let url = reqwest::Url::parse(url).map_err(|_| i18n::t("skills.bad_url").to_string())?;
    if !open_vsx(&url) {
        return Err(i18n::t("skills.bad_url").into());
    }
    pado_core::net::allow(url.as_str()).map_err(|b| i18n::core(&b.to_string()).into_owned())?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let ok = attempt.url().scheme() == "https" && pado_core::net::allow(attempt.url().as_str()).is_ok();
            if ok && attempt.previous().len() <= 5 { attempt.follow() } else { attempt.stop() }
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
pub fn search(query: &str) -> Result<Vec<Listing>, String> {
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
    let answer = serde_json::from_slice(&get(at.as_str(), MAX_JSON)?).map_err(|_| i18n::t("settings.themes.unreadable").to_string())?;
    Ok(vsix::listings(&answer))
}

/// Fetches one extension and takes its themes and snippets. Refused when Open VSX publishes no
/// digest for it or the file is not the one it published. Nothing is written.
pub fn fetch(item: &Listing) -> Result<(vsix::Extracted, String), String> {
    let digest = item.sha256.as_deref().ok_or(i18n::t("settings.themes.no_digest"))?;
    let published = String::from_utf8_lossy(&get(digest, 4096)?).into_owned();
    let bytes = get(&item.download, vsix::MAX_VSIX)?;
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
        let _one = pado_core::net::serial();
        pado_core::net::set(true, &[]);
        assert!(offline());
        // Offline mode's gate refuses each way to Open VSX before a connection, with the reason.
        let said_offline = |e: String| assert!(e.contains("오프라인 모드라"), "{e}");
        said_offline(search("owl").unwrap_err());
        said_offline(search("").unwrap_err());
        let signed = Listing { id: "a.b".into(), name: "B".into(), description: String::new(), version: "1".into(), downloads: 0, verified: false, download: "https://open-vsx.org/x.vsix".into(), sha256: Some("https://open-vsx.org/x.sha256".into()) };
        said_offline(fetch(&signed).unwrap_err());
        pado_core::net::set(false, &[]);
        assert!(!offline());
        // Elsewhere, or plain http, is refused before any connection.
        for url in ["https://example.com/x.vsix", "http://open-vsx.org/api", "https://open-vsx.org.evil.example/x"] {
            assert_eq!(get(url, 10).unwrap_err(), i18n::t("skills.bad_url"), "{url}");
        }
        let unsigned = Listing { sha256: None, ..signed };
        assert_eq!(fetch(&unsigned).unwrap_err(), i18n::t("settings.themes.no_digest"));
    }
}
