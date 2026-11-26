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
            .join("MairiePilot"),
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

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Interface language: "en" or "fr".
    pub language: String,
    pub ollama_url: String,
    pub default_model: String,
    pub embed_model: String,
    pub context_length: u32,
    pub thinking: bool,
    pub use_knowledge: bool,
    pub openproject_url: String,
    pub openproject_token: String,
    pub openproject_enabled: bool,
    /// True on the organisation's server: this computer serves its AI to the others.
    pub share_enabled: bool,
    /// Set when this PC is signed in to an organisation's server: the
    /// server's name, the session, and the account.
    pub remote_name: String,
    pub remote_key: String,
    pub account_username: String,
    pub account_name: String,
    pub account_role: String,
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
    /// The organisation's name as shown in the sidebar, e.g. "Mairie de Saint-Aubin".
    pub organisation_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "fr".into(),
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
            remote_name: String::new(),
            remote_key: String::new(),
            account_username: String::new(),
            account_name: String::new(),
            account_role: String::new(),
            calendar_enabled: false,
            calendar_name: String::new(),
            calendar_source: String::new(),
            microsoft_client_id: String::new(),
            google_client_id: String::new(),
            google_client_secret: String::new(),
            organisation_name: String::new(),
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
