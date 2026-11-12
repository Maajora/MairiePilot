//! Sharing one computer's AI with others on the same network.
//!
//! The powerful PC turns sharing on: it then answers on the local network,
//! protected by an access code, and announces itself so other PCs can find it
//! without anyone typing an address. On the other PCs the app works as usual;
//! only the model runs elsewhere.
//!
//! Requests are relayed to the local Ollama as they are, so everything the app
//! does locally (chat, model downloads, personas, document search) also works
//! remotely. Traffic is not encrypted: this is meant for a trusted office or
//! home network, not for the internet.
use crate::hardware::Specs;
use crate::store::Person;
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
/// The people who may connect, each with their own access code. Changes
/// apply to the next request: removing someone cuts them off at once.
static PEOPLE: Mutex<Vec<Person>> = Mutex::new(Vec::new());
/// Who used this computer's AI lately: (person, their computer, last seen).
static USERS: Mutex<Vec<(String, String, Instant)>> = Mutex::new(Vec::new());

pub fn set_people(people: Vec<Person>) {
    // Someone who has been removed no longer shows as active.
    USERS.lock().unwrap().retain(|(name, _, _)| people.iter().any(|person| person.name == *name));
    *PEOPLE.lock().unwrap() = people;
}

/// The person an access code belongs to, if any.
fn person_for(code: &str) -> Option<String> {
    let people = PEOPLE.lock().unwrap();
    // Check every code, so the time taken says nothing about which matched.
    let mut found = None;
    for person in people.iter() {
        if same(code, &person.code) {
            found = Some(person.name.clone());
        }
    }
    found
}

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

/// An access code that is easy to read out and type: 8 characters, no look-alikes.
pub fn new_key() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    (0..8).map(|_| ALPHABET[rand::random::<usize>() % ALPHABET.len()] as char).collect()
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
        let beacon = json!({ "localpilot": 1, "name": host_name(), "port": PORT }).to_string();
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

/// Compare without stopping at the first difference, so timing reveals nothing.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Handle one connection: identify the person by their access code, then pass the request to
/// the local Ollama and stream its answer back.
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

    let Some(person) = person_for(header(KEY_HEADER).unwrap_or("")) else {
        std::thread::sleep(Duration::from_secs(1)); // slows down guessing
        return respond(&mut client, "401 Unauthorized", &json!({ "error": "The access code is not correct." }));
    };
    {
        let computer: String = header("x-localpilot-user").unwrap_or("").chars().take(60).collect();
        let mut users = USERS.lock().unwrap();
        match users.iter_mut().find(|(known, _, _)| *known == person) {
            Some(entry) => *entry = (person.clone(), computer, Instant::now()),
            None => users.push((person.clone(), computer, Instant::now())),
        }
    }
    if request_line.split(' ').nth(1) == Some("/localpilot/hello") {
        let specs = SPECS.lock().unwrap().clone();
        return respond(&mut client, "200 OK", &json!({ "name": host_name(), "person": person, "specs": specs }));
    }

    let Ok(mut upstream) = TcpStream::connect(LOCAL_OLLAMA) else {
        return respond(&mut client, "503 Service Unavailable", &json!({ "error": "Ollama is not running on the computer that shares its AI." }));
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
        if beacon["localpilot"].as_u64() != Some(1) {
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

/// Check an address and access code. Returns the computer's name and, when
/// it has been measured, its hardware.
pub fn hello(base_url: &str, key: &str) -> Result<(String, Option<Specs>), String> {
    let response = ureq::get(&format!("{}/localpilot/hello", base_url.trim_end_matches('/')))
        .set(KEY_HEADER, key.trim())
        .timeout(Duration::from_secs(6))
        .call();
    match response {
        Ok(r) => {
            let data: Value = r.into_json().map_err(|e| e.to_string())?;
            let specs = serde_json::from_value(data["specs"].clone()).ok();
            Ok((data["name"].as_str().unwrap_or("Computer").to_string(), specs))
        }
        Err(ureq::Error::Status(401, _)) => Err("The access code is not correct.".into()),
        Err(ureq::Error::Status(code, _)) => Err(format!("That computer answered with an error ({code}).")),
        Err(_) => Err("Could not reach that computer. Check that LocalPilot is open there with sharing turned on, and that both are on the same network.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_codes_are_readable_and_differ() {
        let (a, b) = (new_key(), new_key());
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        assert!(!a.contains(['O', '0', 'I', '1']));
        assert_ne!(a, b);
    }

    #[test]
    fn each_person_is_recognised_by_their_own_code_only() {
        set_people(vec![Person { name: "Marie".into(), code: "AAAA2222".into() }, Person { name: "Karim".into(), code: "BBBB3333".into() }]);
        assert_eq!(person_for("BBBB3333").as_deref(), Some("Karim"));
        assert_eq!(person_for("AAAA2222").as_deref(), Some("Marie"));
        assert_eq!(person_for("CCCC4444"), None);
        assert_eq!(person_for(""), None);
        // Removing Marie leaves Karim's access untouched.
        set_people(vec![Person { name: "Karim".into(), code: "BBBB3333".into() }]);
        assert_eq!(person_for("AAAA2222"), None);
        assert_eq!(person_for("BBBB3333").as_deref(), Some("Karim"));
    }

    #[test]
    fn code_comparison_is_exact() {
        assert!(same("ABCD2345", "ABCD2345"));
        assert!(!same("ABCD2345", "ABCD2346"));
        assert!(!same("ABCD2345", "ABCD234"));
        assert!(!same("", "ABCD2345"));
    }
}
