//! One app-owned index per canonical folder, shared by the UI, board and thin MCP clients.
//! CBM's daemon/graph registry design is adapted to an in-memory Rust cache; see notices.
use crate::{Index, chart::Chart};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(300);
const MAX_ROOTS: usize = 4;
const MAX_WIRE: u64 = 128 * 1024;

struct Entry {
    chart: Chart,
    used: Instant,
}
#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    builds: usize,
}

impl Cache {
    fn prune(&mut self) {
        self.entries.retain(|_, e| e.used.elapsed() < IDLE);
    }

    fn chart(&mut self, root: &Path) -> &mut Chart {
        self.prune();
        if !self.entries.contains_key(root) {
            if self.entries.len() >= MAX_ROOTS {
                if let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .map(|(p, _)| p.clone())
                {
                    self.entries.remove(&oldest);
                }
            }
            self.builds += 1;
            self.entries.insert(
                root.to_path_buf(),
                Entry {
                    chart: Chart::open(root),
                    used: Instant::now(),
                },
            );
        }
        let e = self.entries.get_mut(root).unwrap();
        e.used = Instant::now();
        e.chart.sync();
        &mut e.chart
    }
}

/// Only loopback, with an unguessable capability per registered project. No disk endpoint file.
pub struct Service {
    address: SocketAddr,
    roots: Arc<Mutex<HashMap<String, PathBuf>>>,
    cache: Arc<Mutex<Cache>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Service {
    pub fn start() -> Result<Self, String> {
        let listener =
            TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let roots = Arc::new(Mutex::new(HashMap::<String, PathBuf>::new()));
        let cache = Arc::new(Mutex::new(Cache::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, c, s) = (roots.clone(), cache.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("pado-chart".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut socket, _)) => {
                            let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
                            let result = (|| -> Result<String, String> {
                                let request = read_message(&socket)?;
                                let root = r
                                    .lock()
                                    .map_err(|_| "해도 등록 잠금 오류")?
                                    .get(request["key"].as_str().unwrap_or(""))
                                    .cloned()
                                    .ok_or("허용되지 않은 해도 요청")?;
                                c.lock()
                                    .map_err(|_| "해도 색인 잠금 오류")?
                                    .chart(&root)
                                    .call(request["name"].as_str().unwrap_or(""), &request["args"])
                            })();
                            let reply = match result {
                                Ok(text) => json!({"text":text}),
                                Err(error) => json!({"error":error}),
                            };
                            let _ = writeln!(socket, "{reply}");
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if let Ok(mut cache) = c.try_lock() {
                                cache.prune();
                            }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            address,
            roots,
            cache,
            stop,
            thread: Some(thread),
        })
    }

    /// Register a trusted folder; this capability grants access to this folder only.
    pub fn client_env(&self, root: &Path) -> Result<HashMap<String, String>, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() {
            return Err("해도 폴더가 아니에요".into());
        }
        let mut roots = self.roots.lock().map_err(|_| "해도 등록 잠금 오류")?;
        let key = if let Some((key, _)) = roots.iter().find(|(_, p)| **p == root) {
            key.clone()
        } else {
            if roots.len() >= 256 {
                return Err("해도 작업 공간이 너무 많아요. 앱을 다시 열어 주세요".into());
            }
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
            let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            roots.insert(key.clone(), root);
            key
        };
        Ok([
            ("PADO_CHART_ADDRESS".into(), self.address.to_string()),
            ("PADO_CHART_KEY".into(), key),
        ]
        .into())
    }

    /// Whether the folder's index is already built (and not let go for being unused): asking it
    /// then costs nothing like building it does.
    pub fn built(&self, root: &Path) -> bool {
        let Ok(root) = root.canonicalize() else { return false };
        self.cache.lock().is_ok_and(|cache| cache.entries.get(&root).is_some_and(|e| e.used.elapsed() < IDLE))
    }

    pub fn with_index<T>(&self, root: &Path, f: impl FnOnce(&Index) -> T) -> Result<T, String> {
        self.with_chart(root, |chart| f(chart.index()))
    }

    pub fn with_chart<T>(&self, root: &Path, f: impl FnOnce(&mut Chart) -> T) -> Result<T, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() {
            return Err("해도 폴더가 아니에요".into());
        }
        let mut cache = self.cache.lock().map_err(|_| "해도 색인 잠금 오류")?;
        Ok(f(cache.chart(&root)))
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_message(socket: &TcpStream) -> Result<Value, String> {
    let mut line = String::new();
    let count = BufReader::new(socket.take(MAX_WIRE + 1))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if count as u64 > MAX_WIRE || !line.ends_with('\n') {
        return Err("해도 요청 크기 또는 형식 오류".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// A client never falls back to a second index when the app is gone.
pub fn forward(address: &str, key: &str, name: &str, args: &Value) -> Result<String, String> {
    let address: SocketAddr = address.parse().map_err(|_| "잘못된 해도 주소")?;
    if !address.ip().is_loopback() {
        return Err("해도는 이 PC 안에서만 연결해요".into());
    }
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(2))
        .map_err(|e| format!("공유 해도에 연결하지 못했어요: {e}"))?;
    socket
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    let request = json!({"key":key,"name":name,"args":args}).to_string();
    if request.len() as u64 >= MAX_WIRE {
        return Err("해도 요청이 너무 커요".into());
    }
    writeln!(socket, "{request}").map_err(|e| e.to_string())?;
    let result = read_message(&socket)?;
    if let Some(error) = result["error"].as_str() {
        return Err(error.to_string());
    }
    result["text"]
        .as_str()
        .map(str::to_string)
        .ok_or("해도 응답 형식 오류".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clients_and_the_board_share_one_index_and_capabilities_are_scoped() {
        let root = std::env::temp_dir().join(format!("pado-shared-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.py"), "def shared():\n    pass\n").unwrap();
        let service = Service::start().unwrap();
        let env = service.client_env(&root).unwrap();
        let call = |key: &str| {
            forward(
                &env["PADO_CHART_ADDRESS"],
                key,
                "chart_find",
                &json!({"name":"shared"}),
            )
        };
        assert!(call("bad").is_err());
        std::thread::scope(|scope| {
            for _ in 0..10 {
                scope.spawn(|| assert!(call(&env["PADO_CHART_KEY"]).unwrap().contains("a.py:1")));
            }
        });
        assert_eq!(
            service
                .with_index(&root.join("."), |i| i.stats().files)
                .unwrap(),
            1
        );
        assert_eq!(service.cache.lock().unwrap().builds, 1);
        assert_eq!(service.client_env(&root).unwrap(), env);
        assert!(forward("192.0.2.1:1234", "bad", "chart_map", &json!({})).is_err());
        {
            let mut cache = service.cache.lock().unwrap();
            cache
                .entries
                .values_mut()
                .for_each(|e| e.used = Instant::now() - IDLE);
            cache.prune();
            assert!(cache.entries.is_empty());
        }
        drop(service);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
