//! Finds a local model server that is already running (Ollama, LM Studio, llama.cpp) so the
//! settings can offer it. Nothing is installed or started: only the three usual addresses on this
//! computer are asked, and only while the settings are open.
use std::{
    sync::{Mutex, atomic::{AtomicBool, Ordering}},
    time::Duration,
};
use serde_json::Value;
use super::provider::{Kind, Link};

/// A server found running, and the provider it is offered as.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: &'static str,
    pub link: Link,
    /// The models it has, as it named them (the first few).
    pub models: Vec<String>,
}

/// The servers asked, where they usually listen.
pub const PLACES: [(&str, &str); 3] = [("Ollama", "http://127.0.0.1:11434"), ("LM Studio", "http://127.0.0.1:1234"), ("llama.cpp", "http://127.0.0.1:8080")];

/// How to start each, for the user to copy: Pado does not run them.
pub const STARTS: [(&str, &str); 4] = [
    ("llama.cpp", "llama-server -m qwen2.5-coder-1.5b-instruct-q8_0.gguf --port 8080"),
    ("Ollama", "ollama pull qwen2.5-coder:1.5b-base"),
    ("LM Studio", "lms server start"),
    ("Zeta 2.1 (GPU 8GB+)", "vllm serve zed-industries/zeta-2.1 --port 8000"),
];

fn get(url: &str) -> Option<Value> {
    pado_core::net::allow(url).ok()?;
    let response = super::provider::client().get(url).timeout(Duration::from_millis(600)).send().ok()?;
    response.status().is_success().then_some(())?;
    response.json().ok()
}

/// The kind a model's name says it is made for: a next-edit model by its family, else plain
/// fill-in-the-middle.
fn kind_of(model: &str, fim: Kind) -> Kind {
    let name = model.to_ascii_lowercase();
    if name.contains("zeta") {
        Kind::Zeta
    } else if name.contains("sweep") || name.contains("next-edit") {
        Kind::Sweep
    } else {
        fim
    }
}

/// The model to offer first: one made for code completion, else the first.
fn pick(models: &[String]) -> Option<&String> {
    let rank = |m: &&String| {
        let n = m.to_ascii_lowercase();
        if n.contains("zeta") || n.contains("sweep") { 0 } else if n.contains("coder") || n.contains("code") { 1 } else { 2 }
    };
    models.iter().min_by_key(rank)
}

/// Asks one place whether a server of `name` is there.
pub fn probe(name: &'static str, base: &str) -> Option<Found> {
    let base = base.trim_end_matches('/');
    let names = |list: Option<&Vec<Value>>, key: &str| -> Vec<String> { list.into_iter().flatten().filter_map(|m| m[key].as_str().map(str::to_string)).take(30).collect() };
    match name {
        "Ollama" => {
            let models = names(get(&format!("{base}/api/tags"))?["models"].as_array(), "name");
            let model = pick(&models).cloned().unwrap_or_default();
            Some(Found { name, link: Link { kind: kind_of(&model, Kind::OpenAi), url: format!("{base}/v1/completions"), model }, models })
        }
        "LM Studio" => {
            let models = names(get(&format!("{base}/v1/models"))?["data"].as_array(), "id");
            let model = pick(&models).cloned().unwrap_or_default();
            Some(Found { name, link: Link { kind: kind_of(&model, Kind::OpenAi), url: format!("{base}/v1/completions"), model }, models })
        }
        _ => {
            // llama-server answers /props with the model it was started with.
            let props = get(&format!("{base}/props"))?;
            let path = props["model_path"].as_str().or(props["default_generation_settings"]["model"].as_str()).unwrap_or("").to_string();
            let model = path.rsplit(['/', '\\']).next().unwrap_or("").to_string();
            let kind = kind_of(&model, Kind::Infill);
            let url = if kind == Kind::Infill { format!("{base}/infill") } else { format!("{base}/completion") };
            Some(Found { name, link: Link { kind, url, model: String::new() }, models: [model].into_iter().filter(|m| !m.is_empty()).collect() })
        }
    }
}

static FOUND: Mutex<Option<Vec<Found>>> = Mutex::new(None);
static LOOKING: AtomicBool = AtomicBool::new(false);

/// Starts a look, off the window's thread, unless one is under way.
pub fn start() {
    if LOOKING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        let found: Vec<Found> = PLACES.iter().filter_map(|(name, base)| probe(name, base)).collect();
        *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
        LOOKING.store(false, Ordering::Relaxed);
    });
}

/// What the last look found; None before the first has finished.
pub fn found() -> Option<Vec<Found>> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn looking() -> bool {
    LOOKING.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A server that answers every GET with `body`, for as many requests as come.
    fn serve(body: String) -> String {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}", body.len(), body);
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn a_running_ollama_is_offered_with_its_code_model() {
        let base = serve(json!({"models":[{"name":"llama3:8b"},{"name":"qwen2.5-coder:1.5b-base"}]}).to_string());
        let found = probe("Ollama", &base).unwrap();
        assert_eq!(found.link, Link { kind: Kind::OpenAi, url: format!("{base}/v1/completions"), model: "qwen2.5-coder:1.5b-base".into() });
        assert_eq!(found.models.len(), 2);
    }

    #[test]
    fn lm_studio_with_zeta_is_offered_as_zeta() {
        let base = serve(json!({"data":[{"id":"zeta-2.1-q4_k_m"}]}).to_string());
        assert_eq!(probe("LM Studio", &base).unwrap().link.kind, Kind::Zeta);
    }

    #[test]
    fn llama_cpp_is_offered_by_what_it_runs() {
        let base = serve(json!({"model_path":"C:\\models\\qwen2.5-coder-1.5b-q8_0.gguf"}).to_string());
        let found = probe("llama.cpp", &base).unwrap();
        assert_eq!((found.link.kind, found.link.url), (Kind::Infill, format!("{base}/infill")));
        let base = serve(json!({"model_path":"/m/sweep-next-edit-1.5b.gguf"}).to_string());
        assert_eq!(probe("llama.cpp", &base).unwrap().link, Link { kind: Kind::Sweep, url: format!("{base}/completion"), model: String::new() });
    }

    #[test]
    fn nothing_there_is_nothing_found() {
        // A port nothing listens on: bound, then let go.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(probe("Ollama", &format!("http://127.0.0.1:{port}")), None);
    }
}
