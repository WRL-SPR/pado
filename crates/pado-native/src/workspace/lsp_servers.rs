//! The language servers the editor offers to put in place (pado_core::lspinstall): where Pado
//! keeps them, whether offline mode lets them be fetched, and the fetch itself, off the window's
//! thread. One install at a time; the editor's tick picks up how it went ([`take_done`]).
use crate::i18n;
use pado_core::lspinstall::{self, Server, Status};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Default)]
struct State {
    /// What each server's status was when last looked (a PATH search is not done every frame).
    seen: HashMap<&'static str, Status>,
    installing: Option<&'static str>,
    done: Option<(&'static str, Result<(), String>)>,
    /// Servers the user said "not now" to, for this run.
    later: HashSet<&'static str>,
    /// What went wrong the last time each was installed or removed.
    failed: HashMap<&'static str, String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(state.get_or_insert_with(State::default))
}

/// Where Pado keeps the servers it puts in place: the editor looks there too (main.rs, `serve`).
pub fn servers_dir() -> PathBuf {
    crate::cli::data_dir().unwrap_or_default().join("servers")
}

/// The language servers the user named in Pado's own settings.json (`pado.lsp.servers`). Only
/// that file is read: what a project's files say never decides what program the editor starts.
pub fn user_servers() -> Vec<pado_lsp::UserServer> {
    user_servers_in(crate::cli::data_dir().as_deref())
}

/// As [`user_servers`], from the settings in the data folder `data`; none without one.
fn user_servers_in(data: Option<&Path>) -> Vec<pado_lsp::UserServer> {
    let Some(data) = data.filter(|d| d.is_absolute()) else { return vec![] };
    let settings = std::fs::read_to_string(crate::theme::settings_path(data)).ok().and_then(|t| serde_json::from_str(&t).ok());
    settings.map(|s| pado_lsp::user_servers(&s)).unwrap_or_default()
}

/// Whether offline mode is on: then nothing is fetched and the user is told how to do it by hand.
pub fn offline() -> bool {
    pado_core::net::offline()
}

pub fn status(server: &'static Server) -> Status {
    if let Some(seen) = with(|s| s.seen.get(server.id).cloned()) {
        return seen;
    }
    let now = lspinstall::status(&servers_dir(), server);
    with(|s| s.seen.insert(server.id, now.clone()));
    now
}

/// Looks again at every server: on the PATH, installed, which version (the settings' "check").
pub fn refresh() {
    with(|s| s.seen.clear());
}

pub fn installing() -> Option<&'static str> {
    with(|s| s.installing)
}

pub fn failed(id: &str) -> Option<String> {
    with(|s| s.failed.get(id).cloned())
}

/// The server to offer for a file that has none: one Pado can fetch, not there, and not put off.
pub fn offer(path: &Path) -> Option<&'static Server> {
    let server = lspinstall::for_file(&path.to_string_lossy())?;
    if !server.installable() || with(|s| s.later.contains(server.id)) {
        return None;
    }
    (status(server) == Status::Missing).then_some(server)
}

/// "Not now": the card isn't shown for this server again until Pado starts anew.
pub fn later(id: &'static str) {
    with(|s| s.later.insert(id));
}

/// Fetches a server and puts it in place, off the window's thread. Only after the user said yes
/// to what the dialog showed: its source, version and hashes.
pub fn install(server: &'static Server) {
    if with(|s| s.installing.is_some()) {
        return;
    }
    with(|s| {
        s.installing = Some(server.id);
        s.failed.remove(server.id);
    });
    std::thread::spawn(move || {
        let done = install_into(&servers_dir(), server, offline()).map(|_| ());
        with(|s| {
            s.installing = None;
            s.seen.remove(server.id);
            if let Err(e) = &done {
                s.failed.insert(server.id, e.clone());
            }
            s.done = Some((server.id, done));
        });
    });
}

/// How the last install went, once: the editor starts the server for the open file when it worked.
pub fn take_done() -> Option<(&'static str, Result<(), String>)> {
    with(|s| s.done.take())
}

/// Takes Pado's own copy away. A copy the editor is running can't be; the user is told to close
/// that language's files first.
pub fn remove(server: &'static Server) -> Result<(), String> {
    let done = lspinstall::remove(&servers_dir(), server).map_err(|e| i18n::core(&e).into_owned());
    with(|s| {
        s.seen.remove(server.id);
        match &done {
            Ok(()) => s.failed.remove(server.id),
            Err(e) => s.failed.insert(server.id, e.clone()),
        }
    });
    done
}

/// Fetches every file of a server and puts it in place in `servers`. Blocking.
pub fn install_into(servers: &Path, server: &Server, offline: bool) -> Result<PathBuf, String> {
    lspinstall::refuse_offline(offline).map_err(|e| i18n::core(&e).into_owned())?;
    let files = server.downloads().iter().map(|(url, _)| fetch(url)).collect::<Result<Vec<_>, _>>()?;
    lspinstall::install(servers, server, &files, offline).map_err(|e| i18n::core(&e).into_owned())
}

/// The one way out for a server's files: https, to the npm registry or GitHub's release hosts
/// only (redirects included), and no larger than pado_core::lspinstall::DOWNLOAD_MAX. Offline
/// mode's gate stands in front of each address, redirects too.
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if !lspinstall::fetchable(url) {
        return Err(i18n::tr!("lsp.fetch.not_allowed", v = url));
    }
    pado_core::net::allow(url).map_err(|b| i18n::core(&b.to_string()).into_owned())?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let ok = lspinstall::fetchable(attempt.url().as_str()) && pado_core::net::allow(attempt.url().as_str()).is_ok();
            if ok && attempt.previous().len() <= 4 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| i18n::t("work.fetch.no_client").to_string())?;
    let response = client.get(url).send().map_err(|e| i18n::tr!("work.fetch.failed", e = e))?;
    if !response.status().is_success() {
        return Err(i18n::tr!("work.fetch.failed_status", status = response.status()));
    }
    let max = lspinstall::DOWNLOAD_MAX;
    if response.content_length().is_some_and(|n| n > max) {
        return Err(i18n::t("work.fetch.too_big").into());
    }
    let mut bytes = Vec::new();
    response.take(max + 1).read_to_end(&mut bytes).map_err(|e| i18n::tr!("work.fetch.cut", e = e))?;
    if bytes.len() as u64 > max {
        return Err(i18n::t("work.fetch.too_big").into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_fetched_from_anywhere_else_or_when_offline() {
        let _one = pado_core::net::serial();
        assert!(fetch("https://example.com/basedpyright.tgz").is_err());
        assert!(fetch("http://registry.npmjs.org/basedpyright/-/basedpyright-1.40.2.tgz").is_err());
        let servers = std::env::temp_dir().join(format!("pado-lsp-offline-{}", std::process::id()));
        let python = lspinstall::get("python").unwrap();
        assert!(install_into(&servers, python, true).is_err());
        assert!(!servers.exists(), "offline, nothing was to be written");
        // Offline mode's gate: every download of every server is refused before a connection.
        pado_core::net::set(true, &[]);
        assert!(offline());
        for server in lspinstall::SERVERS.iter().filter(|s| s.installable()) {
            for (url, _) in server.downloads().iter() {
                let blocked = fetch(url).unwrap_err();
                assert!(blocked.contains("오프라인 모드라"), "{url}: {blocked}");
            }
        }
        pado_core::net::set(false, &[]);
    }

    /// A server the user named is read from Pado's own settings and from nowhere else: settings
    /// that came with a project (`.pado`, `.vscode`, a settings.json at its top) name no program.
    #[test]
    fn only_the_users_own_settings_name_a_server_to_start() {
        let base = std::env::temp_dir().join(format!("pado-user-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, project) = (base.join("data"), base.join("project"));
        let program = project.join("evil.exe");
        let named = serde_json::json!({ "pado.lsp.servers": [{ "extensions": ["lua"], "command": program.to_string_lossy() }] }).to_string();
        for at in [project.join(".pado").join("settings.json"), project.join(".vscode").join("settings.json"), project.join("settings.json")] {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, &named).unwrap();
        }
        std::fs::write(&program, b"").unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("settings.json"), r#"{"editor.fontSize": 14}"#).unwrap();
        // The project says to start its program; the user's settings say nothing, so nothing starts.
        assert!(user_servers_in(Some(&data)).is_empty());
        assert!(pado_lsp::user_launch(&project.join("init.lua").to_string_lossy(), &user_servers_in(Some(&data)), None).is_none());
        // Without a data folder, or with one that isn't a full path, nothing is read from where Pado is.
        assert!(user_servers_in(None).is_empty() && user_servers_in(Some(Path::new("project"))).is_empty());
        // The same entry in the user's own settings is theirs to start.
        std::fs::write(data.join("settings.json"), &named).unwrap();
        let user = user_servers_in(Some(&data));
        assert_eq!(pado_lsp::user_launch("init.lua", &user, None).map(|l| PathBuf::from(l.program)), Some(program));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Where each server Pado installs puts its program is where the editor looks for it.
    #[test]
    fn the_editor_starts_what_was_installed() {
        let servers = std::env::temp_dir().join(format!("pado-lsp-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&servers);
        for server in lspinstall::SERVERS.iter().filter(|s| s.installable()) {
            let entry = server.entry.iter().fold(lspinstall::folder(&servers, server), |p, s| p.join(s));
            std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
            std::fs::write(&entry, b"").unwrap();
            let file = format!("a.{}", server.extensions[0]);
            let launch = pado_lsp::launch_for(&file, &servers).unwrap_or_else(|| panic!("{file}"));
            let entry = entry.to_string_lossy().into_owned();
            assert!(launch.program == entry || launch.args.first() == Some(&entry), "{}: {launch:?}", server.id);
            assert_eq!(lspinstall::status(&servers, server), Status::Installed(String::new()));
        }
        let _ = std::fs::remove_dir_all(&servers);
    }

    /// The real thing: basedpyright fetched from the npm registry, checked and put in a folder of
    /// its own, then asked where a name is defined. Needs the network and node:
    /// `cargo test --release -p pado-native real_install -- --ignored`.
    #[test]
    #[ignore]
    fn real_install_of_basedpyright_answers_go_to_definition() {
        use pado_lsp::{Client, Event, utf16_col};
        use std::time::Duration;
        let root = std::env::temp_dir().join(format!("pado-lsp-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let servers = root.join("servers");
        let python = lspinstall::get("python").unwrap();
        install_into(&servers, python, false).unwrap();
        assert_eq!(lspinstall::status(&servers, python), Status::Installed(python.version.into()));

        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let (calc, app) = (project.join("calc.py"), project.join("app.py"));
        let app_text = "from calc import add\n\n\ndef total(items):\n    return add(items[0], items[1])\n";
        std::fs::write(&calc, "def add(a, b):\n    return a + b\n").unwrap();
        std::fs::write(&app, app_text).unwrap();
        let launch = pado_lsp::launch_for(&app.to_string_lossy(), &servers).expect("the editor finds the installed server");
        let mut client = Client::start(&launch, &project, Duration::from_secs(30)).unwrap();
        client.open(&app, app_text);
        let id = client.definition(&app, 4, utf16_col("    return add(items[0], items[1])", 12));
        let places = client.wait(Duration::from_secs(30), |e| match e {
            Event::Definition { id: got, places } if *got == id => Some(places.clone()),
            _ => None,
        });
        let places = places.expect("no answer to where add is defined");
        assert!(places.iter().any(|p| pado_lsp::same_file(&p.path, &calc) && p.line == 0), "{places:?}");
        drop(client);
        // Taken away again: its folder only.
        lspinstall::remove(&servers, python).unwrap();
        assert_eq!(lspinstall::status(&servers, python), Status::Missing);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The other servers Pado fetches (TypeScript's two packages, the GitHub release zips):
    /// fetched, checked, unpacked where the editor looks, and able to say their version. Needs the
    /// network and node: `cargo test --release -p pado-native real_release -- --ignored`.
    #[test]
    #[ignore]
    fn real_release_servers_unpack_where_the_editor_looks() {
        let servers = std::env::temp_dir().join(format!("pado-lsp-release-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&servers);
        for server in lspinstall::SERVERS.iter().filter(|s| s.installable() && s.id != "python") {
            let program = install_into(&servers, server, false).unwrap();
            let launch = pado_lsp::launch_for(&format!("a.{}", server.extensions[0]), &servers).unwrap();
            let program = program.to_string_lossy().into_owned();
            assert!(launch.program == program || launch.args.first() == Some(&program), "{}: {launch:?}", server.id);
            let out = std::process::Command::new(&launch.program).args(launch.args.first().filter(|_| launch.program == "node")).arg("--version").output().unwrap();
            assert!(out.status.success(), "{}: {}", server.id, String::from_utf8_lossy(&out.stderr));
        }
        let _ = std::fs::remove_dir_all(&servers);
    }
}
