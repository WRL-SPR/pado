//! The language servers the editor knows (ROADMAP.md, "편집기 기본기"): which one goes with which
//! files, and, for those Pado can put in place itself, the one version it offers, where that comes
//! from and what it must hash to. A server on the PATH is used as it is; one that isn't there is
//! offered to the user, who sees the exact source before saying yes.
//!
//! What is fetched is pinned twice: by version (an exact npm version or a GitHub release tag) and by
//! content (the npm registry's `dist.integrity`, SHA-512, or the SHA-256 GitHub lists for the
//! release file). Anything else is refused before it is unpacked. Nothing runs while installing:
//! npm's install scripts don't, because npm doesn't; the files are unpacked with the system's `tar`.
//!
//! Each server Pado installs has a folder of its own, `servers/<id>`, swapped in whole, with the
//! version it holds in `VERSION`. The shell does the fetching (it has the HTTP client and the
//! offline gate); everything here works on bytes already in hand.
use std::path::{Path, PathBuf};

/// What a fetched file must hash to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// Hex, as GitHub lists it for a release file.
    Sha256(&'static str),
    /// A subresource-integrity string (`sha512-…`), as the npm registry gives it.
    Sri(&'static str),
}

/// One npm package of a server, fetched as its registry tarball.
pub struct Package {
    pub name: &'static str,
    pub integrity: &'static str,
    /// The tarball's size, for the question asked before fetching.
    pub bytes: u64,
}

/// Where a server comes from.
pub enum Source {
    /// Tarballs from registry.npmjs.org at the server's version, each unpacked to
    /// `node_modules/<name>` in the server's folder.
    Npm(&'static [Package]),
    /// One zip from a GitHub release, unpacked into the server's folder (a single top folder in the
    /// zip is taken off).
    Release { url: &'static str, sha256: &'static str, bytes: u64 },
    /// Pado doesn't fetch it; [`Server::manual`] says how.
    Manual,
}

pub struct Server {
    /// Also its folder's name under `servers`.
    pub id: &'static str,
    pub name: &'static str,
    /// File name endings, without the dot.
    pub extensions: &'static [&'static str],
    pub version: &'static str,
    pub license: &'static str,
    pub source: Source,
    /// The program looked for on the PATH; empty for one only Pado's own copy is used of.
    pub program: &'static str,
    /// What starts it, inside its folder, when Pado put it there. pado-lsp's `launch_for` looks
    /// in the same place.
    pub entry: &'static [&'static str],
    /// How to put it in place by hand: the command to run.
    pub manual: &'static str,
    /// Whether the editor starts it yet. ESLint and Tailwind run next to a file's own server,
    /// which the editor doesn't do yet; they are listed so the user knows where they stand.
    pub runs: bool,
}

/// The hosts a server's files are fetched from, and the hosts GitHub sends release files on to.
pub const HOSTS: &[&str] = &["registry.npmjs.org", "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
/// A file larger than this is given up on.
pub const DOWNLOAD_MAX: u64 = 64 << 20;

pub const SERVERS: &[Server] = &[
    Server {
        id: "python",
        name: "Python (basedpyright)",
        extensions: &["py", "pyi"],
        version: "1.40.2",
        license: "MIT",
        source: Source::Npm(&[Package { name: "basedpyright", integrity: "sha512-9uld8+5tZC2Gxf8nIynyunK0N4xn01W1ApzLMXDAcuA8uJq2QSfldYn9gSbxn9MWR8wmHDo7GaEHLhlnLFHaJA==", bytes: 6_210_925 }]),
        program: "",
        entry: &["node_modules", "basedpyright", "langserver.index.js"],
        manual: "npm install --global basedpyright@1.40.2",
        runs: true,
    },
    Server {
        // TypeScript 7, the native compiler, is its own language server; its program is in a
        // package of its own for each platform.
        id: "typescript",
        name: "TypeScript/JavaScript",
        extensions: &["ts", "mts", "cts", "tsx", "js", "mjs", "cjs", "jsx"],
        version: "7.0.2",
        license: "Apache-2.0",
        source: Source::Npm(&[
            Package { name: "typescript", integrity: "sha512-8FYau96o3NKOhbjKi/qNvG/W5jhzxkbdm5sj9AbZ/5T5sWqn3hJgLfGx27sRKZWTvyzCP8dLRBTf5tBTSRVUNA==", bytes: 365_612 },
            Package { name: "@typescript/typescript-win32-x64", integrity: "sha512-0BQ3HkAHHlKLSp1qRvf3SUhGpGsDuhB/jgFw75guyqbxJqEaS0Cw/VFO8i2nHglJUzQCRtMMR/IBAKE3ETMC4g==", bytes: 9_776_626 },
        ]),
        program: "",
        entry: &["node_modules", "typescript", "bin", "tsc"],
        manual: "npm install --global typescript@7.0.2",
        runs: true,
    },
    Server {
        id: "rust",
        name: "Rust (rust-analyzer)",
        extensions: &["rs"],
        version: "2026-11-16",
        license: "MIT OR Apache-2.0",
        source: Source::Release {
            url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-11-16/rust-analyzer-x86_64-pc-windows-msvc.zip",
            sha256: "dbf0c36ec54cf727d34cc40c9994fe71b7d52e3c28a3112c3deca1aba46fbc8f",
            bytes: 18_054_633,
        },
        program: "rust-analyzer",
        entry: &["rust-analyzer.exe"],
        manual: "rustup component add rust-analyzer",
        runs: true,
    },
    Server {
        id: "cpp",
        name: "C/C++ (clangd)",
        extensions: &["c", "h", "cpp", "cc", "cxx", "hpp", "hh", "hxx"],
        version: "23.1.0",
        license: "Apache-2.0 WITH LLVM-exception",
        source: Source::Release {
            url: "https://github.com/clangd/clangd/releases/download/23.1.0/clangd-windows-23.1.0.zip",
            sha256: "23412a240756a162e7b98a282f36aa2a23a88db5ce16a0cbc4fef7253768c810",
            bytes: 29_690_805,
        },
        program: "clangd",
        entry: &["bin", "clangd.exe"],
        manual: "winget install LLVM.LLVM",
        runs: true,
    },
    Server {
        id: "go",
        name: "Go (gopls)",
        extensions: &["go"],
        version: "0.24.0",
        license: "BSD-3-Clause",
        // Published as source only: Go builds it.
        source: Source::Manual,
        program: "gopls",
        entry: &[],
        manual: "go install golang.org/x/tools/gopls@v0.24.0",
        runs: true,
    },
    Server {
        id: "csharp",
        name: "C# (csharp-ls)",
        extensions: &["cs"],
        version: "0.29.0",
        license: "MIT",
        // A .NET tool: the .NET SDK installs it.
        source: Source::Manual,
        program: "csharp-ls",
        entry: &[],
        manual: "dotnet tool install --global csharp-ls --version 0.29.0",
        runs: true,
    },
    Server {
        id: "eslint",
        name: "ESLint",
        extensions: &[],
        version: "4.10.0",
        license: "MIT",
        source: Source::Manual,
        program: "vscode-eslint-language-server",
        entry: &[],
        manual: "npm install --global vscode-langservers-extracted@4.10.0",
        runs: false,
    },
    Server {
        id: "tailwind",
        name: "Tailwind CSS",
        extensions: &[],
        version: "0.16.0",
        license: "MIT",
        source: Source::Manual,
        program: "tailwindcss-language-server",
        entry: &[],
        manual: "npm install --global @tailwindcss/language-server@0.16.0",
        runs: false,
    },
];

pub fn get(id: &str) -> Option<&'static Server> {
    SERVERS.iter().find(|s| s.id == id)
}

/// The server the editor would start for a file, by its name.
pub fn for_file(path: &str) -> Option<&'static Server> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    SERVERS.iter().find(|s| s.runs && s.extensions.contains(&ext.as_str()))
}

impl Server {
    /// Whether Pado can fetch it itself.
    pub fn installable(&self) -> bool {
        !matches!(self.source, Source::Manual)
    }

    /// What is fetched, in order, and what each must hash to.
    pub fn downloads(&self) -> Vec<(String, Check)> {
        match &self.source {
            Source::Npm(packages) => packages.iter().map(|p| (npm_url(p.name, self.version), Check::Sri(p.integrity))).collect(),
            Source::Release { url, sha256, .. } => vec![(url.to_string(), Check::Sha256(sha256))],
            Source::Manual => vec![],
        }
    }

    /// How much is fetched, all told.
    pub fn bytes(&self) -> u64 {
        match &self.source {
            Source::Npm(packages) => packages.iter().map(|p| p.bytes).sum(),
            Source::Release { bytes, .. } => *bytes,
            Source::Manual => 0,
        }
    }
}

/// A package's tarball on the registry: `@scope/name` is fetched as `@scope/name/-/name-1.0.0.tgz`.
pub fn npm_url(name: &str, version: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz")
}

/// Whether Pado may fetch from `url`: https, to one of [`HOSTS`].
pub fn fetchable(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    HOSTS.contains(&host)
}

/// Where a server stands on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Pado's own copy, and the version it holds.
    Installed(String),
    /// One the user put on the PATH.
    OnPath(PathBuf),
    Missing,
}

/// The folder Pado keeps a server in.
pub fn folder(servers: &Path, server: &Server) -> PathBuf {
    servers.join(server.id)
}

/// Pado's own copy first (the editor starts that one), then the PATH.
pub fn status(servers: &Path, server: &Server) -> Status {
    let dir = folder(servers, server);
    if !server.entry.is_empty() && server.entry.iter().fold(dir.clone(), |p, s| p.join(s)).is_file() {
        let version = std::fs::read_to_string(dir.join("VERSION")).unwrap_or_default();
        return Status::Installed(version.trim().to_string());
    }
    match on_path(server.program) {
        Some(found) => Status::OnPath(found),
        None => Status::Missing,
    }
}

/// Whether Pado's copy is older (or newer) than the version this Pado offers.
pub fn outdated(server: &Server, status: &Status) -> bool {
    matches!(status, Status::Installed(v) if v != server.version)
}

/// A program on the PATH, as Windows would find it (with `.exe` or `.cmd` added).
pub fn on_path(program: &str) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }
    let names: Vec<String> = if cfg!(windows) { ["exe", "cmd"].iter().map(|e| format!("{program}.{e}")).collect() } else { vec![program.to_string()] };
    std::env::split_paths(&std::env::var_os("PATH")?).flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>()).find(|p| p.is_file())
}

/// Why nothing is fetched, when offline mode is on.
pub fn refuse_offline(offline: bool) -> Result<(), String> {
    if offline {
        return Err("오프라인 모드라 언어 서버를 내려받지 않아요".into());
    }
    Ok(())
}

#[cfg(feature = "lsp-install")]
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Whether `bytes` are what `check` pins.
#[cfg(feature = "lsp-install")]
pub fn matches(check: Check, bytes: &[u8]) -> bool {
    use sha2::{Digest, Sha256, Sha512};
    match check {
        Check::Sha256(hex) => Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>() == hex,
        Check::Sri(sri) => sri.strip_prefix("sha512-").is_some_and(|want| base64(&Sha512::digest(bytes)) == want),
    }
}

/// Puts a server in place from its downloads (in [`Server::downloads`] order): only when each is
/// what Pado pins. Unpacked aside first and then swapped in whole, so a copy in use is left as it
/// was. Nothing outside the server's folder is touched and nothing is run. Blocking.
#[cfg(feature = "lsp-install")]
pub fn install(servers: &Path, server: &Server, files: &[Vec<u8>], offline: bool) -> Result<PathBuf, String> {
    refuse_offline(offline)?;
    let wanted = server.downloads();
    if wanted.is_empty() {
        return Err("Pado가 직접 설치하지 않는 언어 서버예요".into());
    }
    if files.len() != wanted.len() {
        return Err("받은 파일 수가 맞지 않아요. 설치하지 않았어요".into());
    }
    for ((url, check), bytes) in wanted.iter().zip(files) {
        if bytes.len() as u64 > DOWNLOAD_MAX {
            return Err("받은 파일이 너무 커요. 설치하지 않았어요".into());
        }
        if !matches(*check, bytes) {
            let name = url.rsplit('/').next().unwrap_or(url);
            return Err(format!("받은 파일({name})이 공개된 것과 달라요(무결성 값이 맞지 않아요). 설치하지 않았어요"));
        }
    }
    let target = folder(servers, server);
    let staging = servers.join(format!("{}.new", server.id));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| -> Result<PathBuf, String> {
        match &server.source {
            Source::Npm(packages) => {
                for (package, bytes) in packages.iter().zip(files) {
                    let unpacked = unpack(&staging, bytes, "pkg.tgz")?;
                    // A registry tarball holds one folder, `package`.
                    let to = package.name.split('/').fold(staging.join("node_modules"), |p, s| p.join(s));
                    std::fs::create_dir_all(to.parent().ok_or("폴더가 없어요")?).map_err(|e| e.to_string())?;
                    std::fs::rename(unpacked.join("package"), &to).map_err(|_| "받은 파일에 package 폴더가 없어요".to_string())?;
                    let _ = std::fs::remove_dir_all(&unpacked);
                }
            }
            Source::Release { .. } => {
                let unpacked = unpack(&staging, &files[0], "release.zip")?;
                // A zip holding a single folder is taken from inside it.
                let inside: Vec<PathBuf> = std::fs::read_dir(&unpacked).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
                let root = match inside.as_slice() {
                    [one] if one.is_dir() => one.clone(),
                    _ => unpacked.clone(),
                };
                for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
                    std::fs::rename(entry.path(), staging.join(entry.file_name())).map_err(|e| e.to_string())?;
                }
                let _ = std::fs::remove_dir_all(&unpacked);
            }
            Source::Manual => unreachable!(),
        }
        if !server.entry.iter().fold(staging.clone(), |p, s| p.join(s)).is_file() {
            return Err("받은 파일에 언어 서버가 없어요".into());
        }
        std::fs::write(staging.join("VERSION"), server.version).map_err(|e| e.to_string())?;
        swap(&staging, &target, &servers.join(format!("{}.old", server.id)))?;
        Ok(server.entry.iter().fold(target.clone(), |p, s| p.join(s)))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Moves `staging` to `target`, the copy there aside to `old` first. When the new one can't be
/// moved in (an antivirus holding it, say), the old one goes back, so a failed update leaves the
/// server that was there.
#[cfg(feature = "lsp-install")]
fn swap(staging: &Path, target: &Path, old: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(old);
    let had = target.exists();
    if had {
        std::fs::rename(target, old).map_err(|_| "언어 서버가 지금 쓰이고 있어요. 그 언어의 파일을 닫은 뒤에 다시 해 주세요".to_string())?;
    }
    if let Err(e) = std::fs::rename(staging, target) {
        if had {
            let _ = std::fs::rename(old, target);
        }
        return Err(e.to_string());
    }
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Unpacks one download into a fresh folder inside `staging`, with Windows' own tar (it reads zip
/// and gzip, and refuses paths that lead out of the folder).
#[cfg(feature = "lsp-install")]
fn unpack(staging: &Path, bytes: &[u8], name: &str) -> Result<PathBuf, String> {
    let into = staging.join(".unpack");
    let _ = std::fs::remove_dir_all(&into);
    std::fs::create_dir_all(&into).map_err(|e| e.to_string())?;
    let file = staging.join(name);
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let out = crate::proc::hidden_command(&system_program("tar.exe")).arg("-xf").arg(&file).arg("-C").arg(&into).output().map_err(|e| format!("압축을 풀지 못했어요: {e}"))?;
    let _ = std::fs::remove_file(&file);
    if !out.status.success() {
        return Err(format!("압축을 풀지 못했어요: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(into)
}

/// Windows' own program `name` (`tar.exe`, `msiexec.exe`) by its full path in System32, which
/// Windows names, not the environment: by name alone, the folder Pado runs from is looked in first.
/// Just `name` where Windows doesn't say.
pub fn system_program(name: &str) -> String {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
        }
        let mut buffer = [0u16; 260];
        // SAFETY: Windows writes at most `buffer.len()` units into the buffer and returns how many.
        let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len > 0 && len < buffer.len() {
            let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len])).join(name);
            if path.is_file() {
                return path.to_string_lossy().into_owned();
            }
        }
    }
    name.into()
}

/// Takes Pado's own copy of a server away. One on the PATH is the user's, and stays.
pub fn remove(servers: &Path, server: &Server) -> Result<(), String> {
    let dir = folder(servers, server);
    if !dir.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(&dir).map_err(|_| "언어 서버가 지금 쓰이고 있어요. 그 언어의 파일을 닫은 뒤에 다시 해 주세요".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-lspinstall-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_server_is_listed_once_and_each_file_finds_its_own() {
        let mut ids: Vec<&str> = SERVERS.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SERVERS.len());
        for id in ["python", "typescript", "rust", "cpp", "go", "csharp", "eslint", "tailwind"] {
            assert!(get(id).is_some(), "{id}");
        }
        assert_eq!(for_file("src/app.PY").map(|s| s.id), Some("python"));
        assert_eq!(for_file("App.tsx").map(|s| s.id), Some("typescript"));
        assert_eq!(for_file("main.rs").map(|s| s.id), Some("rust"));
        assert_eq!(for_file("a.hpp").map(|s| s.id), Some("cpp"));
        assert_eq!(for_file("main.go").map(|s| s.id), Some("go"));
        assert!(for_file("notes.md").is_none() && for_file("Makefile").is_none());
    }

    #[test]
    fn what_is_fetched_is_pinned_by_version_and_content() {
        for server in SERVERS {
            // An exact version: no ranges, tags or "latest".
            assert!(server.version.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-'), "{}: {}", server.id, server.version);
            assert!(!server.manual.is_empty(), "{}", server.id);
            if server.installable() {
                assert!(!server.entry.is_empty() && server.bytes() > 0 && server.bytes() < DOWNLOAD_MAX, "{}", server.id);
            }
            for (url, check) in server.downloads() {
                assert!(fetchable(&url), "{url}");
                assert!(url.contains(server.version), "{url} is not at {}", server.version);
                match check {
                    Check::Sha256(hex) => assert!(hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()), "{url}"),
                    Check::Sri(sri) => assert!(sri.starts_with("sha512-") && sri.len() == 7 + 88, "{url}"),
                }
            }
        }
        assert_eq!(npm_url("@typescript/typescript-win32-x64", "7.0.2"), "https://registry.npmjs.org/@typescript/typescript-win32-x64/-/typescript-win32-x64-7.0.2.tgz");
        assert!(!fetchable("http://registry.npmjs.org/x") && !fetchable("https://registry.npmjs.org.evil.example/x") && !fetchable("https://example.com/"));
    }

    #[cfg(feature = "lsp-install")]
    #[test]
    fn base64_reads_as_the_registry_writes_it() {
        assert_eq!((base64(b""), base64(b"f"), base64(b"fo"), base64(b"foo"), base64(b"foob")), ("".into(), "Zg==".into(), "Zm8=".into(), "Zm9v".into(), "Zm9vYg==".into()));
    }

    #[cfg(feature = "lsp-install")]
    #[test]
    fn a_file_that_is_not_the_pinned_one_is_refused_and_nothing_is_left() {
        let servers = temp("refuse");
        let python = get("python").unwrap();
        let err = install(&servers, python, &[b"not basedpyright".to_vec()], false).unwrap_err();
        assert!(err.contains("무결성"), "{err}");
        let err = install(&servers, get("rust").unwrap(), &[b"PK\x03\x04 not the release".to_vec()], false).unwrap_err();
        assert!(err.contains("무결성"), "{err}");
        // Too few files, and a server Pado doesn't fetch.
        assert!(install(&servers, get("typescript").unwrap(), &[vec![]], false).is_err());
        assert!(install(&servers, get("go").unwrap(), &[], false).is_err());
        assert!(std::fs::read_dir(&servers).unwrap().next().is_none(), "something was left behind");
        assert_eq!(status(&servers, python), Status::Missing);
        // What the pins are checked with: the empty input's well-known hashes.
        assert!(matches(Check::Sha256("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), b""));
        assert!(matches(Check::Sri("sha512-z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg=="), b""));
        assert!(!matches(Check::Sri("sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="), b""));
        let _ = std::fs::remove_dir_all(&servers);
    }

    #[cfg(feature = "lsp-install")]
    #[test]
    fn a_swap_that_fails_halfway_puts_the_old_server_back() {
        let servers = temp("swap");
        let (staging, target, old) = (servers.join("rust.new"), servers.join("rust"), servers.join("rust.old"));
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("VERSION"), "old").unwrap();
        // No new copy to move in: the move fails after the old one went aside.
        assert!(swap(&staging, &target, &old).is_err());
        assert_eq!(std::fs::read_to_string(target.join("VERSION")).unwrap(), "old");
        assert!(!old.exists());
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("VERSION"), "new").unwrap();
        swap(&staging, &target, &old).unwrap();
        assert_eq!(std::fs::read_to_string(target.join("VERSION")).unwrap(), "new");
        assert!(!old.exists() && !staging.exists());
        let _ = std::fs::remove_dir_all(&servers);
    }

    #[cfg(windows)]
    #[test]
    fn windows_programs_are_taken_from_system32_whatever_the_environment_says() {
        let system = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32")).unwrap();
        for name in ["tar.exe", "msiexec.exe"] {
            let found = PathBuf::from(system_program(name));
            assert!(found.is_absolute() && found.to_string_lossy().eq_ignore_ascii_case(&system.join(name).to_string_lossy()), "{}", found.display());
        }
        assert_eq!(system_program("pado-no-such-program.exe"), "pado-no-such-program.exe");
    }

    #[cfg(feature = "lsp-install")]
    #[test]
    fn offline_nothing_is_installed() {
        let servers = temp("offline");
        let err = install(&servers, get("python").unwrap(), &[vec![]], true).unwrap_err();
        assert_eq!(err, refuse_offline(true).unwrap_err());
        assert!(refuse_offline(false).is_ok());
        assert!(std::fs::read_dir(&servers).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&servers);
    }

    #[test]
    fn pados_own_copy_is_found_with_its_version_and_taken_away_again() {
        let servers = temp("status");
        let rust = get("rust").unwrap();
        std::fs::create_dir_all(folder(&servers, rust)).unwrap();
        std::fs::write(folder(&servers, rust).join("rust-analyzer.exe"), b"").unwrap();
        std::fs::write(folder(&servers, rust).join("VERSION"), "2026-01-01\n").unwrap();
        let now = status(&servers, rust);
        assert_eq!(now, Status::Installed("2026-01-01".into()));
        assert!(outdated(rust, &now) && !outdated(rust, &Status::Installed(rust.version.into())) && !outdated(rust, &Status::Missing));
        remove(&servers, rust).unwrap();
        assert!(!folder(&servers, rust).exists());
        // Gone twice is fine.
        remove(&servers, rust).unwrap();
        // A server with no PATH name and no copy is missing.
        assert_eq!(status(&servers, get("python").unwrap()), Status::Missing);
        assert!(on_path("").is_none() && on_path("pado-no-such-program-anywhere").is_none());
        let _ = std::fs::remove_dir_all(&servers);
    }
}
