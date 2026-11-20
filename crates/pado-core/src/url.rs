//! Small helpers for addresses.

/// The host of a URL, lower-case, without user or port. `\` ends the host as `/` does, as reqwest
/// (WHATWG) reads it: `http://evil.com\@127.0.0.1/` goes to `evil.com`.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
    let host = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
    host.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backslash_ends_the_host_as_reqwest_reads_it() {
        assert_eq!(host_of(r"http://evil.com\@127.0.0.1/"), "evil.com");
        assert_eq!(host_of(r"https://evil.com:443\@[::1]/x"), "evil.com");
        assert_eq!(host_of(r"http://evil.com\\@localhost"), "evil.com");
        assert_eq!(host_of(r"http://127.0.0.1\x"), "127.0.0.1");
        // No `://`, so no host, which the gate refuses.
        assert_eq!(host_of(r"http:\\evil.com\@127.0.0.1/"), "");
        assert_eq!(host_of("https://User@Example.COM:8443/a?b"), "example.com");
    }
}
