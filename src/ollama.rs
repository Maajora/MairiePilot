//! Thin client for the Ollama runtime, which downloads and runs the models.
use crate::{hardware::hide_window, store};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn agent() -> ureq::Agent {
    // No overall timeout: downloads and generations legitimately run for minutes.
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(4)).build()
}

fn explain(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or_else(|| if body.is_empty() { format!("Ollama answered {code}") } else { body })
        }
        ureq::Error::Transport(_) => "The model runtime (Ollama) is not running.".to_string(),
    }
}

/// A request to the runtime. When the models run on another computer, the
/// access code travels with every request.
fn request(method: &str, path: &str) -> ureq::Request {
    let settings = store::settings();
    let request = agent().request(method, &format!("{}{path}", settings.ollama_url.trim_end_matches('/')));
    if settings.remote() { request.set("x-localpilot-key", &settings.remote_key).set("x-localpilot-user", &crate::share::host_name()) } else { request }
}

fn post(path: &str, body: &Value) -> Result<ureq::Response, String> {
    request("POST", path).send_json(body).map_err(explain)
}

/// Read a newline-delimited JSON stream until it ends or `cancel` is set.
/// Dropping the connection is what tells Ollama to stop working.
fn read_lines(response: ureq::Response, cancel: &AtomicBool, mut on_item: impl FnMut(&Value)) -> Result<Option<Value>, String> {
    let mut last = None;
    for line in BufReader::new(response.into_reader()).lines() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(last);
        }
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let item: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(error) = item["error"].as_str() {
            return Err(error.to_string());
        }
        on_item(&item);
        last = Some(item);
    }
    Ok(last)
}

pub struct Status {
    pub running: bool,
    pub installed: bool,
    pub version: String,
}

fn binary_installed() -> bool {
    let mut probe = Command::new(if cfg!(windows) { "where" } else { "which" });
    probe.arg("ollama").stdout(Stdio::null()).stderr(Stdio::null());
    hide_window(&mut probe);
    probe.status().map(|s| s.success()).unwrap_or(false)
}

pub fn status() -> Status {
    let version = request("GET", "/api/version")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()
        .and_then(|r| r.into_json::<Value>().ok())
        .and_then(|v| v["version"].as_str().map(String::from));
    match version {
        Some(version) => Status { running: true, installed: true, version },
        None => Status { running: false, installed: binary_installed(), version: String::new() },
    }
}

/// Start the Ollama server if it is installed but not running.
pub fn start() -> bool {
    if status().running {
        return true;
    }
    if store::settings().remote() {
        return false; // the runtime lives on another computer
    }
    let mut serve = Command::new("ollama");
    serve.arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    hide_window(&mut serve);
    if serve.spawn().is_err() {
        return false;
    }
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(500));
        if status().running {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub name: String,
    pub size_gb: f64,
    /// What the runtime says the model can do ("vision", "tools", "thinking"…).
    pub capabilities: Vec<String>,
}

impl Installed {
    /// Embedding models help with document search; they cannot chat.
    pub fn is_helper(&self) -> bool {
        self.name.to_lowercase().contains("embed")
    }
}

pub fn list() -> Result<Vec<Installed>, String> {
    let data: Value = request("GET", "/api/tags").call().map_err(explain)?.into_json().map_err(|e| e.to_string())?;
    Ok(data["models"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|m| {
                    Some(Installed { name: m["name"].as_str()?.to_string(), size_gb: (m["size"].as_f64().unwrap_or(0.0) / 1e8).round() / 10.0, capabilities: Vec::new() })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// What a model can do, e.g. "tools" or "thinking".
pub fn capabilities(model: &str) -> Vec<String> {
    post("/api/show", &json!({ "model": model }))
        .ok()
        .and_then(|r| r.into_json::<Value>().ok())
        .and_then(|v| v["capabilities"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()))
        .unwrap_or_default()
}

/// Download a model. `on_progress` receives (bytes done, bytes total, step).
pub fn pull(model: &str, cancel: &AtomicBool, mut on_progress: impl FnMut(u64, u64, &str)) -> Result<(), String> {
    let response = post("/api/pull", &json!({ "model": model, "stream": true }))?;
    // A model is several layers, each reporting its own progress.
    let mut layers: Vec<(String, u64, u64)> = Vec::new();
    read_lines(response, cancel, |item| {
        if let (Some(digest), Some(total)) = (item["digest"].as_str(), item["total"].as_u64()) {
            let done = item["completed"].as_u64().unwrap_or(0);
            match layers.iter_mut().find(|l| l.0 == digest) {
                Some(layer) => layer.1 = done,
                None => layers.push((digest.to_string(), done, total)),
            }
        }
        let done = layers.iter().map(|l| l.1).sum();
        let total = layers.iter().map(|l| l.2).sum();
        on_progress(done, total, item["status"].as_str().unwrap_or(""));
    })?;
    Ok(())
}

pub fn delete(model: &str) -> Result<(), String> {
    request("DELETE", "/api/delete").send_json(json!({ "model": model })).map_err(explain)?;
    Ok(())
}

/// Streaming chat. `on_chunk` receives Ollama's message objects as they
/// arrive; the final object (with timing statistics) is returned.
pub fn chat(mut body: Value, cancel: &AtomicBool, on_chunk: impl FnMut(&Value)) -> Result<Option<Value>, String> {
    body["stream"] = json!(true);
    read_lines(post("/api/chat", &body)?, cancel, on_chunk)
}

/// One-shot answer constrained to a JSON schema.
pub fn generate_json(model: &str, messages: Value, schema: Value, options: Value) -> Result<Value, String> {
    let mut body = json!({ "model": model, "messages": messages, "format": schema, "stream": false, "think": false, "options": options });
    let response = match post("/api/chat", &body) {
        // Models without a reasoning mode reject the "think" switch.
        Err(e) if e.to_lowercase().contains("think") => {
            body.as_object_mut().unwrap().remove("think");
            post("/api/chat", &body)?
        }
        other => other?,
    };
    let data: Value = response.into_json().map_err(|e| e.to_string())?;
    serde_json::from_str(data["message"]["content"].as_str().unwrap_or("")).map_err(|_| "The model did not return usable examples; try again.".to_string())
}

pub fn embed(model: &str, input: &[String]) -> Result<Vec<Vec<f32>>, String> {
    let data: Value = post("/api/embed", &json!({ "model": model, "input": input }))?.into_json().map_err(|e| e.to_string())?;
    let vectors = data["embeddings"].as_array().ok_or("Ollama returned no embeddings.")?;
    Ok(vectors
        .iter()
        .map(|v| v.as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_default())
        .collect())
}

/// Create a model: a persona on top of an existing model (`from`), or an
/// import of an uploaded GGUF file (`files`).
pub fn create(mut body: Value, mut on_status: impl FnMut(&str)) -> Result<(), String> {
    body["stream"] = json!(true);
    let never = AtomicBool::new(false);
    read_lines(post("/api/create", &body)?, &never, |item| {
        if let Some(status) = item["status"].as_str() {
            on_status(status);
        }
    })?;
    Ok(())
}

pub fn has_blob(digest: &str) -> bool {
    request("HEAD", &format!("/api/blobs/{digest}")).call().is_ok()
}

pub fn push_blob(digest: &str, file: &std::path::Path) -> Result<(), String> {
    let reader = std::fs::File::open(file).map_err(|e| e.to_string())?;
    request("POST", &format!("/api/blobs/{digest}")).send(reader).map_err(explain)?;
    Ok(())
}

/// Measure real generation speed (tokens per second) with a short answer.
pub fn benchmark(model: &str) -> Result<f64, String> {
    let ask = |think: bool| {
        let mut body = json!({
            "model": model,
            "messages": [{ "role": "user", "content": "Write a five-sentence paragraph about why the sea is salty." }],
            "options": { "num_predict": 160 }
        });
        if !think {
            body["think"] = json!(false);
        }
        chat(body, &AtomicBool::new(false), |_| {})
    };
    let last = match ask(false) {
        Err(e) if e.to_lowercase().contains("think") => ask(true)?,
        other => other?,
    };
    let last = last.ok_or("The model produced no answer.")?;
    speed_of(&last).ok_or_else(|| "The model produced no answer.".to_string())
}

/// Tokens per second from Ollama's final statistics.
pub fn speed_of(last: &Value) -> Option<f64> {
    let tokens = last["eval_count"].as_f64()?;
    let nanos = last["eval_duration"].as_f64()?;
    (nanos > 0.0).then(|| (tokens / nanos * 1e10).round() / 10.0)
}
