//! Organisation accounts.
//!
//! A company runs MairiePilot on one computer that serves the models (the
//! "server"). That computer keeps the organisation's own database — a single
//! SQLite file in its data folder, nothing hosted elsewhere — holding the
//! accounts and a copy of each person's conversations.
//!
//! People sign in from their own PCs with a username and password.
//! Administrators create and remove accounts and can read the conversations
//! of the organisation's accounts; the sign-in screen tells users so.
//!
//! This file has both halves: the database (used on the server) and the calls
//! a signed-in PC makes to it. The network routes are in share.rs.
use crate::chat::Chat;
use crate::store;
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SESSION_DAYS: i64 = 30;
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// "admin" or "user".
    pub role: String,
    pub disabled: bool,
    pub created_at: String,
    /// Last request, as local "YYYY-MM-DD HH:MM"; empty if never.
    pub last_seen: String,
    pub chats: i64,
    pub requests: i64,
}

impl User {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

/// A conversation as listed for an administrator.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub model: String,
    pub updated_at: String,
    pub messages: i64,
}

// ---------------------------------------------------------------- database

static DB: Mutex<Option<Connection>> = Mutex::new(None);
/// Wrong-password counts per username, to slow down guessing.
static FAILURES: Mutex<Option<HashMap<String, (u32, Instant)>>> = Mutex::new(None);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn stamp(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(unix, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

/// Run `work` on the organisation's database, creating it on first use.
fn with_db<T>(work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
    let mut guard = DB.lock().unwrap();
    if guard.is_none() {
        let conn = Connection::open(store::file("organisation.db")).map_err(|e| format!("Could not open the organisation's database: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS users (
                 id INTEGER PRIMARY KEY,
                 username TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 display_name TEXT NOT NULL,
                 password_hash TEXT NOT NULL,
                 role TEXT NOT NULL DEFAULT 'user',
                 disabled INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 last_seen INTEGER NOT NULL DEFAULT 0,
                 requests INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS sessions (
                 token_hash TEXT PRIMARY KEY,
                 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                 last_seen INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS chats (
                 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                 id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 model TEXT NOT NULL,
                 updated_at TEXT NOT NULL,
                 messages INTEGER NOT NULL,
                 data TEXT NOT NULL,
                 PRIMARY KEY (user_id, id)
             );
             CREATE INDEX IF NOT EXISTS chats_by_user ON chats (user_id, updated_at DESC);",
        )
        .map_err(|e| format!("Could not prepare the organisation's database: {e}"))?;
        *guard = Some(conn);
    }
    work(guard.as_ref().unwrap()).map_err(|e| match e {
        rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation => "That username is already taken.".to_string(),
        other => format!("The organisation's database reported an error: {other}"),
    })
}

/// Forget the open database (tests point the app at a fresh folder).
#[cfg(test)]
pub fn reset_for_tests() {
    *DB.lock().unwrap() = None;
    *FAILURES.lock().unwrap() = None;
}

fn hash_password(password: &str) -> Result<String, String> {
    if password.chars().count() < 8 {
        return Err("The password needs at least 8 characters.".into());
    }
    Argon2::default().hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng)).map(|h| h.to_string()).map_err(|e| e.to_string())
}

fn password_matches(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|hash| Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
}

fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

const USER_COLUMNS: &str = "u.id, u.username, u.display_name, u.role, u.disabled, u.created_at, u.last_seen, u.requests, (SELECT COUNT(*) FROM chats c WHERE c.user_id = u.id)";

fn user_from(row: &rusqlite::Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        display_name: row.get(2)?,
        role: row.get(3)?,
        disabled: row.get::<_, i64>(4)? != 0,
        created_at: stamp(row.get(5)?),
        last_seen: stamp(row.get(6)?),
        requests: row.get(7)?,
        chats: row.get(8)?,
    })
}

/// True once the organisation has been created (it has an administrator).
pub fn exists() -> bool {
    store::file("organisation.db").exists() && with_db(|db| db.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get::<_, i64>(0))).unwrap_or(0) > 0
}

pub fn create_user(username: &str, display_name: &str, password: &str, role: &str) -> Result<User, String> {
    let username = username.trim();
    if username.is_empty() || !username.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err("A username may contain letters, digits, dots, dashes and underscores.".into());
    }
    let display = if display_name.trim().is_empty() { username } else { display_name.trim() };
    let role = if role == "admin" { "admin" } else { "user" };
    let hash = hash_password(password)?;
    with_db(|db| {
        db.execute("INSERT INTO users (username, display_name, password_hash, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![username, display, hash, role, now()])?;
        db.query_row(&format!("SELECT {USER_COLUMNS} FROM users u WHERE u.id = ?1"), [db.last_insert_rowid()], user_from)
    })
}

pub fn list_users() -> Result<Vec<User>, String> {
    with_db(|db| {
        let mut query = db.prepare(&format!("SELECT {USER_COLUMNS} FROM users u ORDER BY u.display_name COLLATE NOCASE"))?;
        let users = query.query_map([], user_from)?.collect();
        users
    })
}

/// Changes to an account; only the fields present are applied.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct UserChange {
    pub id: i64,
    pub password: Option<String>,
    pub disabled: Option<bool>,
    pub role: Option<String>,
    pub display_name: Option<String>,
}

fn admins_left_without(db: &Connection, id: i64) -> rusqlite::Result<i64> {
    db.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0 AND id != ?1", [id], |r| r.get(0))
}

pub fn update_user(change: &UserChange) -> Result<(), String> {
    let new_hash = change.password.as_deref().map(hash_password).transpose()?;
    let loses_admin = change.disabled == Some(true) || change.role.as_deref().is_some_and(|r| r != "admin");
    let outcome = with_db(|db| {
        if loses_admin && admins_left_without(db, change.id)? == 0 {
            return Ok(false);
        }
        if let Some(hash) = &new_hash {
            db.execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![hash, change.id])?;
        }
        if let Some(disabled) = change.disabled {
            db.execute("UPDATE users SET disabled = ?1 WHERE id = ?2", params![disabled as i64, change.id])?;
        }
        if let Some(role) = &change.role {
            db.execute("UPDATE users SET role = ?1 WHERE id = ?2", params![if role == "admin" { "admin" } else { "user" }, change.id])?;
        }
        if let Some(name) = change.display_name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            db.execute("UPDATE users SET display_name = ?1 WHERE id = ?2", params![name, change.id])?;
        }
        // A new password or a disabled account ends that person's sessions everywhere.
        if new_hash.is_some() || change.disabled == Some(true) {
            db.execute("DELETE FROM sessions WHERE user_id = ?1", [change.id])?;
        }
        Ok(true)
    })?;
    if outcome { Ok(()) } else { Err("The organisation must keep at least one active administrator.".into()) }
}

/// Remove an account with its sessions and stored conversations.
pub fn delete_user(id: i64) -> Result<(), String> {
    let outcome = with_db(|db| {
        if admins_left_without(db, id)? == 0 {
            return Ok(false);
        }
        db.execute("DELETE FROM users WHERE id = ?1", [id])?;
        Ok(true)
    })?;
    if outcome { Ok(()) } else { Err("The organisation must keep at least one active administrator.".into()) }
}

/// Check a username and password. On success returns a session token (shown
/// to nobody; the PC keeps it) and the account.
pub fn login(username: &str, password: &str) -> Result<(String, User), String> {
    let key = username.trim().to_lowercase();
    if let Some((count, since)) = FAILURES.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        if *count >= MAX_FAILURES && since.elapsed() < LOCKOUT {
            return Err("Too many wrong passwords. Wait a minute and try again.".into());
        }
    }
    let found = with_db(|db| {
        db.query_row(&format!("SELECT {USER_COLUMNS}, u.password_hash FROM users u WHERE u.username = ?1"), [username.trim()], |row| Ok((user_from(row)?, row.get::<_, String>(9)?))).optional()
    })?;
    let user = match found {
        Some((user, hash)) if password_matches(password, &hash) => user,
        _ => {
            let mut failures = FAILURES.lock().unwrap();
            let entry = failures.get_or_insert_with(HashMap::new).entry(key).or_insert((0, Instant::now()));
            *entry = (if entry.1.elapsed() > LOCKOUT { 1 } else { entry.0 + 1 }, Instant::now());
            // The same answer whether the username exists or not.
            return Err("The username or password is not correct.".into());
        }
    };
    if user.disabled {
        return Err("This account has been disabled. Ask your administrator.".into());
    }
    if let Some(failures) = FAILURES.lock().unwrap().as_mut() {
        failures.remove(&key);
    }
    let token: String = (0..32).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
    with_db(|db| {
        db.execute("DELETE FROM sessions WHERE last_seen < ?1", [now() - SESSION_DAYS * 86400])?;
        db.execute("INSERT INTO sessions (token_hash, user_id, last_seen) VALUES (?1, ?2, ?3)", params![token_hash(&token), user.id, now()])
    })?;
    Ok((token, user))
}

/// The account a session token belongs to, if it is still valid. Counts the request.
pub fn authenticate(token: &str) -> Option<User> {
    if token.len() != 64 {
        return None;
    }
    let hash = token_hash(token);
    with_db(|db| {
        let user = db
            .query_row(
                &format!("SELECT {USER_COLUMNS} FROM users u JOIN sessions s ON s.user_id = u.id WHERE s.token_hash = ?1 AND u.disabled = 0 AND s.last_seen > ?2"),
                params![hash, now() - SESSION_DAYS * 86400],
                user_from,
            )
            .optional()?;
        if let Some(user) = &user {
            db.execute("UPDATE users SET last_seen = ?1, requests = requests + 1 WHERE id = ?2", params![now(), user.id])?;
            db.execute("UPDATE sessions SET last_seen = ?1 WHERE token_hash = ?2", params![now(), hash])?;
        }
        Ok(user)
    })
    .ok()
    .flatten()
}

pub fn logout(token: &str) {
    let _ = with_db(|db| db.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash(token)]));
}

/// Keep a copy of one of a person's conversations.
pub fn store_chat(user_id: i64, chat: &Chat) -> Result<(), String> {
    let data = serde_json::to_string(chat).map_err(|e| e.to_string())?;
    with_db(|db| {
        db.execute(
            "INSERT INTO chats (user_id, id, title, model, updated_at, messages, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (user_id, id) DO UPDATE SET title = ?3, model = ?4, updated_at = ?5, messages = ?6, data = ?7",
            params![user_id, chat.id, chat.title, chat.model, chat.updated_at, chat.messages.len() as i64, data],
        )
    })?;
    Ok(())
}

pub fn remove_chat(user_id: i64, chat_id: &str) -> Result<(), String> {
    with_db(|db| db.execute("DELETE FROM chats WHERE user_id = ?1 AND id = ?2", params![user_id, chat_id]))?;
    Ok(())
}

pub fn chats_of(user_id: i64) -> Result<Vec<ChatSummary>, String> {
    with_db(|db| {
        let mut query = db.prepare("SELECT id, title, model, updated_at, messages FROM chats WHERE user_id = ?1 ORDER BY updated_at DESC LIMIT 500")?;
        let chats = query
            .query_map([user_id], |row| Ok(ChatSummary { id: row.get(0)?, title: row.get(1)?, model: row.get(2)?, updated_at: local_time(&row.get::<_, String>(3)?), messages: row.get(4)? }))?
            .collect();
        chats
    })
}

fn local_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_else(|_| rfc3339.to_string())
}

pub fn chat_of(user_id: i64, chat_id: &str) -> Result<Chat, String> {
    let data = with_db(|db| db.query_row("SELECT data FROM chats WHERE user_id = ?1 AND id = ?2", params![user_id, chat_id], |r| r.get::<_, String>(0)).optional())?;
    serde_json::from_str(&data.ok_or("That conversation no longer exists.")?).map_err(|e| e.to_string())
}

// ------------------------------------------------- calls from a signed-in PC

/// True when this PC is the organisation's server.
pub fn is_server() -> bool {
    let settings = store::settings();
    settings.share_enabled && !settings.remote()
}

pub(crate) fn call(method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let settings = store::settings();
    let request = ureq::request(method, &format!("{}{path}", settings.ollama_url.trim_end_matches('/')))
        .set("x-localpilot-key", &settings.remote_key)
        .set("x-localpilot-user", &crate::share::host_name())
        .timeout(Duration::from_secs(20));
    let result = match body {
        Some(body) => request.send_json(body),
        None => request.call(),
    };
    match result {
        Ok(response) => response.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(_, response)) => Err(response.into_json::<Value>().ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| "The organisation's server refused the request.".into())),
        Err(_) => Err("Could not reach the organisation's server.".into()),
    }
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|_| "The organisation's server sent an answer this version does not understand.".to_string())
}

/// Sign in to an organisation's server. Returns (session token, account, server name).
pub fn sign_in(base_url: &str, username: &str, password: &str) -> Result<(String, User, String), String> {
    let response = ureq::post(&format!("{}/localpilot/login", base_url.trim_end_matches('/'))).timeout(Duration::from_secs(10)).send_json(json!({ "username": username.trim(), "password": password }));
    match response {
        Ok(r) => {
            let data: Value = r.into_json().map_err(|e| e.to_string())?;
            Ok((data["token"].as_str().unwrap_or("").to_string(), parse(data["user"].clone())?, data["name"].as_str().unwrap_or("Server").to_string()))
        }
        Err(ureq::Error::Status(_, r)) => Err(r.into_json::<Value>().ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| "Sign-in was refused.".into())),
        Err(_) => Err("Could not reach that computer. Check that MairiePilot is open there with the organisation server turned on, and that both are on the same network.".into()),
    }
}

/// A conversation without its pictures and attached documents, which are
/// not copied to the server (only their names are).
fn without_pictures(chat: &Chat) -> Chat {
    let mut copy = chat.clone();
    for message in copy.messages.iter_mut() {
        if !message.images.is_empty() {
            message.content = format!("[{} picture(s) attached]\n{}", message.images.len(), message.content);
            message.images.clear();
        }
        if !message.files.is_empty() {
            let names: Vec<&str> = message.files.iter().map(|f| f.name.as_str()).collect();
            message.content = format!("[document(s) attached: {}]\n{}", names.join(", "), message.content);
            message.files.clear();
        }
    }
    copy
}

/// Send a copy of a conversation to the organisation's server, in the
/// background. Does nothing on a PC that is not signed in to one.
pub fn sync_chat(chat: &Chat) {
    if !store::settings().remote() {
        return;
    }
    let copy = without_pictures(chat);
    std::thread::spawn(move || {
        let _ = call("POST", "/localpilot/chats", serde_json::to_value(&copy).ok().as_ref());
    });
}

pub fn sync_chat_deleted(chat_id: &str) {
    if !store::settings().remote() {
        return;
    }
    let id = chat_id.to_string();
    std::thread::spawn(move || {
        let _ = call("POST", "/localpilot/chats/delete", Some(&json!({ "id": id })));
    });
}

// Administration: directly on the server, over the network from elsewhere.

pub fn admin_users() -> Result<Vec<User>, String> {
    if is_server() { list_users() } else { parse(call("GET", "/localpilot/admin/users", None)?) }
}

pub fn admin_create_user(username: &str, display_name: &str, password: &str, role: &str) -> Result<User, String> {
    if is_server() {
        create_user(username, display_name, password, role)
    } else {
        parse(call("POST", "/localpilot/admin/users", Some(&json!({ "username": username, "display_name": display_name, "password": password, "role": role })))?)
    }
}

pub fn admin_update_user(change: &UserChange) -> Result<(), String> {
    if is_server() { update_user(change) } else { call("POST", "/localpilot/admin/users/update", serde_json::to_value(change).ok().as_ref()).map(|_| ()) }
}

pub fn admin_delete_user(id: i64) -> Result<(), String> {
    if is_server() { delete_user(id) } else { call("POST", "/localpilot/admin/users/delete", Some(&json!({ "id": id }))).map(|_| ()) }
}

pub fn admin_chats(user_id: i64) -> Result<Vec<ChatSummary>, String> {
    if is_server() { chats_of(user_id) } else { parse(call("GET", &format!("/localpilot/admin/chats?user={user_id}"), None)?) }
}

pub fn admin_chat(user_id: i64, chat_id: &str) -> Result<Chat, String> {
    if is_server() { chat_of(user_id, chat_id) } else { parse(call("GET", &format!("/localpilot/admin/chat?user={user_id}&id={}", crate::oauth::encode(chat_id)), None)?) }
}

/// An easy-to-read first password for a new account.
pub fn suggest_password() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    (0..12).map(|_| ALPHABET[rand::random::<usize>() % ALPHABET.len()] as char).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::chat::Message;

    /// Tests that touch the database share one folder and must not overlap.
    pub static LOCK: Mutex<()> = Mutex::new(());

    pub fn fresh_database() -> std::sync::MutexGuard<'static, ()> {
        let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("localpilot-org-test-{}", rand::random::<u32>()));
        std::env::set_var("LOCALPILOT_DATA", &dir);
        reset_for_tests();
        guard
    }

    #[test]
    fn accounts_can_be_created_signed_in_and_removed() {
        let _db = fresh_database();
        assert!(!exists());
        let admin = create_user("it.admin", "IT Admin", "correct horse", "admin").unwrap();
        let marie = create_user("marie", "Marie Curie", "radium-1898", "user").unwrap();
        assert!(exists() && admin.is_admin() && !marie.is_admin());
        assert_eq!(create_user("MARIE", "", "another-pass", "user").unwrap_err(), "That username is already taken.");
        assert_eq!(create_user("paul", "", "short", "user").unwrap_err(), "The password needs at least 8 characters.");
        assert!(create_user("bad name!", "", "long-enough", "user").is_err());

        let (token, who) = login("Marie", "radium-1898").unwrap();
        assert_eq!(who.display_name, "Marie Curie");
        assert_eq!(authenticate(&token).unwrap().username, "marie");
        assert!(authenticate(&"0".repeat(64)).is_none());
        assert_eq!(login("marie", "wrong").unwrap_err(), "The username or password is not correct.");
        assert_eq!(login("nobody", "whatever").unwrap_err(), "The username or password is not correct.");

        delete_user(marie.id).unwrap();
        assert!(authenticate(&token).is_none());
        assert_eq!(list_users().unwrap().len(), 1);
    }

    #[test]
    fn disabling_or_resetting_an_account_signs_it_out_everywhere() {
        let _db = fresh_database();
        create_user("admin", "", "admin-password", "admin").unwrap();
        let karim = create_user("karim", "", "first-password", "user").unwrap();
        let (token, _) = login("karim", "first-password").unwrap();

        update_user(&UserChange { id: karim.id, password: Some("second-password".into()), ..Default::default() }).unwrap();
        assert!(authenticate(&token).is_none());
        assert!(login("karim", "first-password").is_err());
        let (token, _) = login("karim", "second-password").unwrap();

        update_user(&UserChange { id: karim.id, disabled: Some(true), ..Default::default() }).unwrap();
        assert!(authenticate(&token).is_none());
        assert_eq!(login("karim", "second-password").unwrap_err(), "This account has been disabled. Ask your administrator.");
    }

    #[test]
    fn the_last_administrator_cannot_be_removed_or_demoted() {
        let _db = fresh_database();
        let admin = create_user("admin", "", "admin-password", "admin").unwrap();
        let expected = "The organisation must keep at least one active administrator.";
        assert_eq!(delete_user(admin.id).unwrap_err(), expected);
        assert_eq!(update_user(&UserChange { id: admin.id, role: Some("user".into()), ..Default::default() }).unwrap_err(), expected);
        assert_eq!(update_user(&UserChange { id: admin.id, disabled: Some(true), ..Default::default() }).unwrap_err(), expected);
        // With a second administrator, the first can go.
        create_user("second", "", "admin-password", "admin").unwrap();
        delete_user(admin.id).unwrap();
    }

    #[test]
    fn repeated_wrong_passwords_lock_the_account_briefly() {
        let _db = fresh_database();
        create_user("admin", "", "admin-password", "admin").unwrap();
        for _ in 0..MAX_FAILURES {
            assert_eq!(login("admin", "guess").unwrap_err(), "The username or password is not correct.");
        }
        // Even the right password is refused during the lockout.
        assert_eq!(login("admin", "admin-password").unwrap_err(), "Too many wrong passwords. Wait a minute and try again.");
    }

    #[test]
    fn conversations_are_kept_per_person_and_go_with_the_account() {
        let _db = fresh_database();
        create_user("admin", "", "admin-password", "admin").unwrap();
        let marie = create_user("marie", "", "radium-1898", "user").unwrap();
        let karim = create_user("karim", "", "karim-password", "user").unwrap();
        let mut chat = Chat { id: "abc123abc123".into(), title: "Budget".into(), model: "m".into(), updated_at: "2026-11-13T09:00:00+00:00".into(), ..Default::default() };
        chat.messages.push(Message { role: "user".into(), content: "What is our Q4 budget?".into(), ..Default::default() });
        store_chat(marie.id, &chat).unwrap();
        chat.messages.push(Message { role: "assistant".into(), content: "I do not have it.".into(), ..Default::default() });
        store_chat(marie.id, &chat).unwrap(); // the same conversation, updated

        let listed = chats_of(marie.id).unwrap();
        assert_eq!((listed.len(), listed[0].messages), (1, 2));
        assert_eq!(chat_of(marie.id, "abc123abc123").unwrap().messages[1].content, "I do not have it.");
        assert!(chats_of(karim.id).unwrap().is_empty());
        assert!(chat_of(karim.id, "abc123abc123").is_err()); // not readable under another account
        assert_eq!(list_users().unwrap().iter().find(|u| u.id == marie.id).unwrap().chats, 1);

        delete_user(marie.id).unwrap();
        assert!(chats_of(marie.id).unwrap().is_empty());
    }

    #[test]
    fn pictures_are_not_copied_to_the_server() {
        let mut chat = Chat::default();
        chat.messages.push(Message { role: "user".into(), content: "My timetable".into(), images: vec!["AAAA".into()], ..Default::default() });
        let copy = without_pictures(&chat);
        assert!(copy.messages[0].images.is_empty());
        assert_eq!(copy.messages[0].content, "[1 picture(s) attached]\nMy timetable");
    }
}
