//! Tiny JSON-file persistence. Everything the app remembers lives in one data
//! directory so it is easy to back up, move, or delete.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let dir = match std::env::var_os("LOCALPILOT_DATA") {
        Some(custom) => PathBuf::from(custom),
        None => dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("LocalPilot"),
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn file(name: &str) -> PathBuf {
    data_dir().join(name)
}

pub fn read<T: DeserializeOwned>(name: &str) -> Option<T> {
    let text = fs::read_to_string(file(name)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write<T: Serialize>(name: &str, value: &T) -> Result<(), String> {
    let target = file(name);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Write to a temporary file first so a crash never leaves a half-written file.
    let tmp = target.with_extension("tmp");
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &target).map_err(|e| e.to_string())
}

pub fn remove(name: &str) {
    let path = file(name);
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

/// Someone allowed to use this computer's AI from their own PC.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
pub struct Person {
    pub name: String,
    pub code: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub ollama_url: String,
    pub default_model: String,
    pub embed_model: String,
    pub context_length: u32,
    pub thinking: bool,
    pub use_knowledge: bool,
    pub openproject_url: String,
    pub openproject_token: String,
    pub openproject_enabled: bool,
    /// Sharing this computer's AI with others on the network.
    pub share_enabled: bool,
    pub share_key: String,
    /// The people allowed to use this computer's AI, each with their own code.
    pub share_people: Vec<Person>,
    /// Set when this PC uses another computer's AI: its name and access code.
    pub remote_name: String,
    pub remote_key: String,
    /// Whether the assistant may use the Mac's calendars in chat, and the
    /// calendar new events go to (empty: the system's default).
    pub calendar_enabled: bool,
    pub calendar_name: String,
    /// Which calendar the assistant uses: "mac", "microsoft" or "google".
    pub calendar_source: String,
    /// The app's registration with Microsoft and Google, for browser sign-in.
    pub microsoft_client_id: String,
    pub google_client_id: String,
    pub google_client_secret: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama_url: LOCAL_OLLAMA.into(),
            default_model: String::new(),
            embed_model: "nomic-embed-text".into(),
            context_length: 8192,
            thinking: false,
            use_knowledge: true,
            openproject_url: String::new(),
            openproject_token: String::new(),
            openproject_enabled: false,
            share_enabled: false,
            share_key: String::new(),
            share_people: Vec::new(),
            remote_name: String::new(),
            remote_key: String::new(),
            calendar_enabled: false,
            calendar_name: String::new(),
            calendar_source: String::new(),
            microsoft_client_id: String::new(),
            google_client_id: String::new(),
            google_client_secret: String::new(),
        }
    }
}

pub const LOCAL_OLLAMA: &str = "http://127.0.0.1:11434";

impl Settings {
    /// True when the models run on another computer.
    pub fn remote(&self) -> bool {
        !self.remote_key.is_empty()
    }
}

pub fn settings() -> Settings {
    read("settings.json").unwrap_or_default()
}

pub fn save_settings(settings: &Settings) {
    let _ = write("settings.json", settings);
}
