//! Serving one computer's AI to the organisation's other computers.
//!
//! The server computer answers on the local network and announces itself so
//! other PCs can find it without anyone typing an address. People sign in
//! with their organisation account (see org.rs); every request then carries
//! their session, so the server knows who is asking.
//!
//! Model requests are relayed to the local Ollama as they are, so everything
//! the app does locally (chat, model downloads, personas, document search)
//! also works remotely. Requests under /localpilot/ are answered here: sign-in,
//! conversation copies, and the administrators' account management.
//!
//! Traffic is not encrypted: this is meant for a trusted office network or a
//! VPN, not for the internet.
use crate::hardware::Specs;
use crate::org;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const PORT: u16 = 11435;
const BEACON_PORT: u16 = 48231;
const KEY_HEADER: &str = "x-localpilot-key";
const LOCAL_OLLAMA: &str = "127.0.0.1:11434";

/// Bumped on every start/stop; background threads quit when it changes.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static SPECS: Mutex<Option<Specs>> = Mutex::new(None);
/// Who used this computer's AI lately: (person, their computer, last seen).
static USERS: Mutex<Vec<(String, String, Instant)>> = Mutex::new(Vec::new());

/// Who used this computer's AI in the last ten minutes: (person, computer).
pub fn users() -> Vec<(String, String)> {
    let mut users = USERS.lock().unwrap();
    users.retain(|(_, _, seen)| seen.elapsed() < Duration::from_secs(600));
    users.iter().map(|(person, computer, _)| (person.clone(), computer.clone())).collect()
}

/// A sharing computer found on the network.
#[derive(Clone, PartialEq)]
pub struct Peer {
    pub name: String,
    pub address: String,
    pub port: u16,
}

pub fn host_name() -> String {
    sysinfo::System::host_name().unwrap_or_else(|| "This computer".into()).trim_end_matches(".local").to_string()
}

/// This computer's address on the local network (no packets are sent).
pub fn local_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// The hardware other PCs are told about, so they recommend models for the
/// computer that actually runs them.
pub fn set_specs(specs: Specs) {
    *SPECS.lock().unwrap() = Some(specs);
}

pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Start answering other computers. Returns an error if the port is taken.
pub fn start() -> Result<(), String> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    // A listener that was just stopped takes a moment to let go of the port.
    let mut attempt = 0;
    let listener = loop {
        match TcpListener::bind(("0.0.0.0", PORT)) {
            Ok(listener) => break listener,
            Err(_) if attempt < 10 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => return Err(format!("Could not start sharing on port {PORT}: {e}")),
        }
    };
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;

    std::thread::spawn(move || {
        while GENERATION.load(Ordering::SeqCst) == generation {
            match listener.accept() {
                Ok((client, _)) => {
                    std::thread::spawn(move || {
                        let _ = client.set_nonblocking(false);
                        let _ = serve(client);
                    });
                }
                Err(_) => std::thread::sleep(Duration::from_millis(150)),
            }
        }
    });

    // Announce this computer every two seconds so others can list it.
    std::thread::spawn(move || {
        let beacon = json!({ "mairiepilot": 1, "name": host_name(), "port": PORT }).to_string();
        while GENERATION.load(Ordering::SeqCst) == generation {
            // Re-read the address each time: laptops change networks.
            let local = local_address();
            let socket = local.as_deref().and_then(|ip| UdpSocket::bind((ip, 0)).ok()).or_else(|| UdpSocket::bind("0.0.0.0:0").ok());
            if let Some(socket) = socket {
                let _ = socket.set_broadcast(true);
                // The whole network, this network's own broadcast address
                // (some systems only deliver that one), and this computer.
                let mut targets = vec!["255.255.255.255".to_string()];
                if let Some((prefix, _)) = local.as_deref().and_then(|ip| ip.rsplit_once('.')) {
                    targets.push(format!("{prefix}.255"));
                }
                for target in targets {
                    let _ = socket.send_to(beacon.as_bytes(), (target.as_str(), BEACON_PORT));
                }
            }
            if let Ok(loopback) = UdpSocket::bind("127.0.0.1:0") {
                let _ = loopback.send_to(beacon.as_bytes(), ("127.0.0.1", BEACON_PORT));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    Ok(())
}

fn respond(client: &mut TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    write!(client, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
}

/// The value of "name" in "/path?name=value&…".
fn query_value(target: &str, name: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    query.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, _)| *key == name).map(|(_, value)| value.replace("%20", " "))
}

/// Answer a request addressed to the server itself (not to a model).
/// Returns the HTTP status and the JSON to send back.
fn answer(method: &str, target: &str, user: &org::User, body: &Value) -> (&'static str, Value) {
    let path = target.split('?').next().unwrap_or("");
    let done = |result: Result<Value, String>| match result {
        Ok(value) => ("200 OK", value),
        Err(error) => ("400 Bad Request", json!({ "error": error })),
    };
    let to_json = |value: Result<Value, serde_json::Error>| value.map_err(|e| e.to_string());
    if path.starts_with("/localpilot/admin/") && !user.is_admin() {
        return ("403 Forbidden", json!({ "error": "Only administrators can do this." }));
    }
    match (method, path) {
        ("GET", "/localpilot/hello") => ("200 OK", json!({ "name": host_name(), "user": user, "specs": SPECS.lock().unwrap().clone() })),
        // A person's own conversations, copied here as they work.
        ("POST", "/localpilot/chats") => done(serde_json::from_value(body.clone()).map_err(|_| "That conversation could not be read.".to_string()).and_then(|chat| org::store_chat(user.id, &chat)).map(|_| json!({}))),
        ("POST", "/localpilot/chats/delete") => done(org::remove_chat(user.id, body["id"].as_str().unwrap_or("")).map(|_| json!({}))),
        // Administration.
        ("GET", "/localpilot/admin/users") => done(org::list_users().and_then(|users| to_json(serde_json::to_value(users)))),
        ("POST", "/localpilot/admin/users") => {
            let field = |name: &str| body[name].as_str().unwrap_or("");
            done(org::create_user(field("username"), field("display_name"), field("password"), field("role")).and_then(|created| to_json(serde_json::to_value(created))))
        }
        ("POST", "/localpilot/admin/users/update") => done(serde_json::from_value::<org::UserChange>(body.clone()).map_err(|e| e.to_string()).and_then(|change| org::update_user(&change)).map(|_| json!({}))),
        ("POST", "/localpilot/admin/users/delete") => done(org::delete_user(body["id"].as_i64().unwrap_or(0)).map(|_| json!({}))),
        ("GET", "/localpilot/admin/chats") => {
            let id = query_value(target, "user").and_then(|u| u.parse().ok()).unwrap_or(0);
            done(org::chats_of(id).and_then(|chats| to_json(serde_json::to_value(chats))))
        }
        ("GET", "/localpilot/admin/chat") => {
            let id = query_value(target, "user").and_then(|u| u.parse().ok()).unwrap_or(0);
            done(org::chat_of(id, &query_value(target, "id").unwrap_or_default()).and_then(|chat| to_json(serde_json::to_value(chat))))
        }
        // The town hall's shared agenda, kept on this server.
        (_, "/localpilot/agenda") | ("POST", "/localpilot/agenda/delete") => done(crate::agenda::serve(method, target, &user.display_name, body)),
        _ => ("404 Not Found", json!({ "error": "Unknown request." })),
    }
}

/// Handle one connection: work out who is asking, then either answer the
/// request here or pass it to the local Ollama and stream its answer back.
fn serve(mut client: TcpStream) -> std::io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(15)))?;
    // Read up to the end of the request's header block.
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = client.read(&mut chunk)?;
        if n == 0 || buffer.len() > 64 * 1024 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("").to_string();
    let headers: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    let header = |name: &str| headers.iter().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()));
    let mut parts = request_line.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let own_request = target.starts_with("/localpilot/");

    // Requests to the server itself carry a small JSON body; read all of it.
    let mut body = Value::Null;
    if own_request {
        let length: usize = header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
        if length > 8 * 1024 * 1024 {
            return respond(&mut client, "413 Payload Too Large", &json!({ "error": "That request is too large." }));
        }
        while buffer.len() < head_end + length {
            let n = client.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..n]);
        }
        body = serde_json::from_slice(&buffer[head_end..]).unwrap_or(Value::Null);
    }

    // Signing in is the one request allowed without a session.
    if (method, target) == ("POST", "/localpilot/login") {
        return match org::login(body["username"].as_str().unwrap_or(""), body["password"].as_str().unwrap_or("")) {
            Ok((token, user)) => respond(&mut client, "200 OK", &json!({ "token": token, "user": user, "name": host_name() })),
            Err(error) => {
                std::thread::sleep(Duration::from_secs(1)); // slows down guessing
                respond(&mut client, "401 Unauthorized", &json!({ "error": error }))
            }
        };
    }
    if (method, target) == ("POST", "/localpilot/logout") {
        org::logout(header(KEY_HEADER).unwrap_or(""));
        return respond(&mut client, "200 OK", &json!({}));
    }
    let Some(user) = org::authenticate(header(KEY_HEADER).unwrap_or("")) else {
        return respond(&mut client, "401 Unauthorized", &json!({ "error": "You are no longer signed in to the organisation's server. Sign in again on the Connections page." }));
    };
    {
        let computer: String = header("x-localpilot-user").unwrap_or("").chars().take(60).collect();
        let mut users = USERS.lock().unwrap();
        match users.iter_mut().find(|(known, _, _)| *known == user.display_name) {
            Some(entry) => *entry = (user.display_name.clone(), computer, Instant::now()),
            None => users.push((user.display_name.clone(), computer, Instant::now())),
        }
    }
    if own_request {
        let (status, reply) = answer(method, target, &user, &body);
        return respond(&mut client, status, &reply);
    }

    let Ok(mut upstream) = TcpStream::connect(LOCAL_OLLAMA) else {
        return respond(&mut client, "503 Service Unavailable", &json!({ "error": "Ollama is not running on the organisation's server." }));
    };
    // Forward the request as if it came from this computer, one request per connection.
    let mut forwarded = format!("{request_line}\r\nhost: {LOCAL_OLLAMA}\r\nconnection: close\r\n");
    for line in &headers {
        let name = line.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if !matches!(name.as_str(), "host" | "connection" | KEY_HEADER | "x-localpilot-user") {
            forwarded.push_str(line);
            forwarded.push_str("\r\n");
        }
    }
    forwarded.push_str("\r\n");
    upstream.write_all(forwarded.as_bytes())?;
    upstream.write_all(&buffer[head_end..])?;

    client.set_read_timeout(None)?;
    let (mut client_in, mut upstream_out) = (client.try_clone()?, upstream.try_clone()?);
    // Request body (uploads) one way, the answer the other way.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut client_in, &mut upstream_out);
        let _ = upstream_out.shutdown(Shutdown::Write);
    });
    let _ = std::io::copy(&mut upstream, &mut client);
    // If the other PC stopped listening (Stop button), this ends Ollama's work too.
    let _ = upstream.shutdown(Shutdown::Both);
    let _ = client.shutdown(Shutdown::Both);
    Ok(())
}

/// Listen for computers announcing themselves on the network.
pub fn discover(wait: Duration) -> Vec<Peer> {
    let mut peers: Vec<Peer> = Vec::new();
    let Ok(socket) = UdpSocket::bind(("0.0.0.0", BEACON_PORT)) else { return peers };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(300)));
    let started = Instant::now();
    let mut packet = [0u8; 1024];
    while started.elapsed() < wait {
        let Ok((n, from)) = socket.recv_from(&mut packet) else { continue };
        let Ok(beacon) = serde_json::from_slice::<Value>(&packet[..n]) else { continue };
        if beacon["mairiepilot"].as_u64() != Some(1) {
            continue;
        }
        let peer = Peer {
            name: beacon["name"].as_str().unwrap_or("Computer").chars().take(60).collect(),
            address: from.ip().to_string(),
            port: beacon["port"].as_u64().unwrap_or(PORT as u64) as u16,
        };
        match peers.iter_mut().find(|known| known.name == peer.name && known.port == peer.port) {
            // Prefer the network address over the loopback one.
            Some(known) if known.address.starts_with("127.") => *known = peer,
            Some(_) => {}
            None => peers.push(peer),
        }
    }
    peers
}

/// Ask the server who we are signed in as and what hardware it has.
pub fn hello(base_url: &str, token: &str) -> Result<(String, Option<Specs>), String> {
    let response = ureq::get(&format!("{}/localpilot/hello", base_url.trim_end_matches('/'))).set(KEY_HEADER, token.trim()).timeout(Duration::from_secs(6)).call();
    match response {
        Ok(r) => {
            let data: Value = r.into_json().map_err(|e| e.to_string())?;
            Ok((data["name"].as_str().unwrap_or("Server").to_string(), serde_json::from_value(data["specs"].clone()).ok()))
        }
        Err(ureq::Error::Status(_, r)) => Err(r.into_json::<Value>().ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| "The server refused the request.".into())),
        Err(_) => Err("Could not reach the organisation's server.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(role: &str) -> org::User {
        org::User { id: 7, username: "marie".into(), display_name: "Marie".into(), role: role.into(), ..Default::default() }
    }

    #[test]
    fn administration_is_refused_to_ordinary_accounts() {
        for (method, target) in [("GET", "/localpilot/admin/users"), ("POST", "/localpilot/admin/users/delete"), ("GET", "/localpilot/admin/chat?user=1&id=x")] {
            let (status, reply) = answer(method, target, &account("user"), &json!({ "id": 1 }));
            assert_eq!(status, "403 Forbidden", "{target}");
            assert_eq!(reply["error"], "Only administrators can do this.");
        }
    }

    #[test]
    fn unknown_requests_are_not_passed_on() {
        assert_eq!(answer("GET", "/localpilot/nothing", &account("admin"), &Value::Null).0, "404 Not Found");
    }

    #[test]
    fn values_are_read_from_the_address() {
        assert_eq!(query_value("/localpilot/admin/chat?user=12&id=abc", "user").as_deref(), Some("12"));
        assert_eq!(query_value("/localpilot/admin/chat?user=12&id=abc", "id").as_deref(), Some("abc"));
        assert_eq!(query_value("/localpilot/admin/users", "user"), None);
    }
}
