//! "Sign in with Microsoft / Google": the browser-based sign-in (OAuth 2.0
//! authorization code flow with PKCE) used for mail and calendar access.
//!
//! The person signs in on the provider's own page in their browser; the app
//! never sees the password. What the app receives is a token, kept in this
//! computer's keychain under this user's session — so every person has their
//! own sign-in on their own PC, including when the models run elsewhere.
use crate::store;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const KEYCHAIN_SERVICE: &str = "MairiePilot sign-in";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Microsoft,
    Google,
}

/// Who signed in.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Identity {
    pub email: String,
    pub name: String,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Microsoft => "Microsoft",
            Provider::Google => "Google",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Provider::Microsoft => "microsoft",
            Provider::Google => "google",
        }
    }

    fn authorize_url(self) -> &'static str {
        match self {
            Provider::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            Provider::Google => "https://accounts.google.com/o/oauth2/v2/auth",
        }
    }

    fn token_url(self) -> &'static str {
        match self {
            Provider::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            Provider::Google => "https://oauth2.googleapis.com/token",
        }
    }

    /// Read and send mail, read and change the calendar, stay signed in.
    fn scopes(self) -> &'static str {
        match self {
            Provider::Microsoft => "offline_access User.Read Mail.Read Mail.Send Calendars.ReadWrite",
            Provider::Google => "https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/gmail.send https://www.googleapis.com/auth/calendar.events",
        }
    }

    /// Where the provider sends the browser back to: this computer only.
    fn redirect(self, port: u16) -> String {
        match self {
            Provider::Microsoft => format!("http://localhost:{port}"),
            Provider::Google => format!("http://127.0.0.1:{port}"),
        }
    }
}

/// The application's registration with the provider: (client id, secret).
/// Taken from Settings, or built in at compile time for packaged releases.
/// Microsoft needs no secret; Google issues one for desktop apps that is
/// not confidential.
pub fn client(provider: Provider) -> Option<(String, String)> {
    let settings = store::settings();
    let pick = |typed: &str, built_in: Option<&'static str>| Some(typed.trim().to_string()).filter(|s| !s.is_empty()).or_else(|| built_in.map(String::from).filter(|s| !s.is_empty()));
    match provider {
        Provider::Microsoft => pick(&settings.microsoft_client_id, option_env!("LOCALPILOT_MICROSOFT_CLIENT_ID")).map(|id| (id, String::new())),
        Provider::Google => {
            let id = pick(&settings.google_client_id, option_env!("LOCALPILOT_GOOGLE_CLIENT_ID"))?;
            let secret = pick(&settings.google_client_secret, option_env!("LOCALPILOT_GOOGLE_CLIENT_SECRET"))?;
            Some((id, secret))
        }
    }
}

/// True when this copy of the app has the provider's registration built in,
/// so people only need to press "Sign in".
pub fn built_in(provider: Provider) -> bool {
    let present = |value: Option<&str>| value.is_some_and(|v| !v.trim().is_empty());
    match provider {
        Provider::Microsoft => present(option_env!("LOCALPILOT_MICROSOFT_CLIENT_ID")),
        Provider::Google => present(option_env!("LOCALPILOT_GOOGLE_CLIENT_ID")) && present(option_env!("LOCALPILOT_GOOGLE_CLIENT_SECRET")),
    }
}

/// True when a Microsoft sign-in page shows no refusal of the app.
fn page_accepts(body: &str) -> bool {
    !(body.contains("unauthorized_client") || body.contains("not enabled for consumers") || body.contains("AADSTS"))
}

/// Which kinds of Microsoft account the registration accepts:
/// (personal accounts such as Outlook.com, work and school accounts).
/// Asks Microsoft for its sign-in pages without signing in.
pub fn microsoft_accounts() -> Result<(bool, bool), String> {
    let (client_id, _) = client(Provider::Microsoft).ok_or("Microsoft sign-in is not set up.")?;
    let accepts = |tenant: &str| -> Result<bool, String> {
        let link = authorize_link(Provider::Microsoft, &client_id, "http://localhost:5000", "check", "check-verifier-0123456789").replace("/common/", &format!("/{tenant}/"));
        let body = ureq::get(&link)
            .set("user-agent", "Mozilla/5.0")
            .timeout(Duration::from_secs(20))
            .call()
            .map_err(|_| "Could not reach Microsoft. Check the internet connection.".to_string())?
            .into_string()
            .unwrap_or_default();
        Ok(page_accepts(&body))
    };
    Ok((accepts("consumers")?, accepts("organizations")?))
}

/// The page where an organisation's Microsoft 365 administrator approves
/// MairiePilot once for everyone (needed when users see "Need admin approval").
pub fn admin_approval_link() -> Option<String> {
    let (client_id, _) = client(Provider::Microsoft)?;
    Some(format!("https://login.microsoftonline.com/common/adminconsent?client_id={}", encode(&client_id)))
}

pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // "%2F" is one encoded byte; a percent sign followed by anything else is kept as it is.
        let encoded = (bytes[i] == b'%' && i + 3 <= bytes.len()).then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok())).flatten();
        match (encoded, bytes[i]) {
            (Some(byte), _) => {
                out.push(byte);
                i += 3;
            }
            (None, b'+') => {
                out.push(b' ');
                i += 1;
            }
            (None, other) => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn random_text(bytes: usize) -> String {
    let raw: Vec<u8> = (0..bytes).map(|_| rand::random::<u8>()).collect();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

/// The PKCE challenge for a verifier (RFC 7636, method S256).
fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn authorize_link(provider: Provider, client_id: &str, redirect: &str, state: &str, verifier: &str) -> String {
    let mut link = format!(
        "{}?client_id={}&response_type=code&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        provider.authorize_url(),
        encode(client_id),
        encode(redirect),
        encode(provider.scopes()),
        encode(state),
        challenge(verifier)
    );
    match provider {
        // Always let the person choose which account to use.
        Provider::Microsoft => link.push_str("&prompt=select_account"),
        // Needed for Google to hand out a token that renews itself.
        Provider::Google => link.push_str("&access_type=offline&prompt=consent"),
    }
    link
}

/// What to tell the person when the provider sends them back without access.
fn refusal(error: &str, detail: &str) -> String {
    // Microsoft reports "your organisation must approve this app" with these codes.
    let needs_admin = ["AADSTS65001", "AADSTS90094", "AADSTS90095", "AADSTS900941", "AADSTS65004"].iter().any(|code| detail.contains(code));
    if needs_admin || (error == "access_denied" && detail.to_lowercase().contains("admin")) {
        return "Your organisation has to approve MairiePilot once before you can sign in. Ask your IT department: Settings → Sign-in setup has the link to send them.".to_string();
    }
    if error == "unauthorized_client" && detail.contains("consumers") {
        return "This Microsoft registration does not accept personal accounts (Outlook.com, Hotmail) yet. Settings → Sign-in setup explains how to allow them.".to_string();
    }
    match error {
        "access_denied" => "Sign-in was not completed. If Microsoft said “Need admin approval”, your IT department has to approve MairiePilot once: Settings → Sign-in setup has the link to send them.".to_string(),
        _ => format!("The provider refused the sign-in: {detail}"),
    }
}

/// The values in "GET /?a=1&b=2 HTTP/1.1".
fn query_of(request_line: &str) -> HashMap<String, String> {
    let target = request_line.split(' ').nth(1).unwrap_or("");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    query.split('&').filter_map(|pair| pair.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}

fn page(heading: &str, text: &str) -> String {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>MairiePilot</title></head><body style=\"font-family:-apple-system,Segoe UI,sans-serif;background:#000;color:#f5f5f7;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><h1 style=\"font-weight:600\">{heading}</h1><p style=\"color:#a1a1a6\">{text}</p></div></body></html>"
    );
    format!("HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
}

/// Wait for the browser to come back from the provider with a code.
fn wait_for_code(listener: &TcpListener, state: &str, cancel: &AtomicBool) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Sign-in was cancelled.".into());
        }
        if started.elapsed() > Duration::from_secs(300) {
            return Err("Sign-in took too long. Try again.".into());
        }
        let Ok((mut browser, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        };
        let _ = browser.set_nonblocking(false);
        let _ = browser.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buffer = [0u8; 8192];
        let n = browser.read(&mut buffer).unwrap_or(0);
        let request = String::from_utf8_lossy(&buffer[..n]).to_string();
        let query = query_of(request.lines().next().unwrap_or(""));
        if query.is_empty() {
            // Browsers also ask for /favicon.ico and the like; ignore those.
            let _ = browser.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            continue;
        }
        if let Some(error) = query.get("error") {
            let detail = query.get("error_description").cloned().unwrap_or_else(|| error.clone());
            let _ = browser.write_all(page("Sign-in was not completed", "You can close this window and try again in MairiePilot.").as_bytes());
            return Err(refusal(error, &detail));
        }
        // The state value proves this reply belongs to the sign-in we started.
        if query.get("state").map(String::as_str) != Some(state) {
            let _ = browser.write_all(page("Sign-in was not completed", "This reply did not match the sign-in in progress.").as_bytes());
            continue;
        }
        if let Some(code) = query.get("code") {
            let _ = browser.write_all(page("You are signed in", "You can close this window and return to MairiePilot.").as_bytes());
            return Ok(code.clone());
        }
    }
}

fn token_request(provider: Provider, form: &[(&str, &str)]) -> Result<Value, String> {
    match ureq::post(provider.token_url()).timeout(Duration::from_secs(20)).send_form(form) {
        Ok(response) => response.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(_, response)) => {
            let detail: Value = response.into_json().unwrap_or_default();
            Err(detail["error_description"].as_str().or(detail["error"].as_str()).unwrap_or("the provider refused the request").lines().next().unwrap_or("").to_string())
        }
        Err(_) => Err(format!("Could not reach {}. Check the internet connection.", provider.label())),
    }
}

/// Access tokens in memory, with the moment they stop being valid.
static TOKENS: Mutex<Option<HashMap<Provider, (String, Instant)>>> = Mutex::new(None);

fn remember(provider: Provider, tokens: &Value) -> Result<String, String> {
    let access = tokens["access_token"].as_str().ok_or("The provider returned no access token.")?.to_string();
    let lifetime = tokens["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
    TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).insert(provider, (access.clone(), Instant::now() + Duration::from_secs(lifetime)));
    // The long-lived token goes to the keychain. Microsoft replaces it on each renewal.
    if let Some(refresh) = tokens["refresh_token"].as_str() {
        keyring::Entry::new(KEYCHAIN_SERVICE, provider.key())
            .and_then(|entry| entry.set_password(refresh))
            .map_err(|e| format!("Could not store the sign-in in the system keychain: {e}"))?;
    }
    Ok(access)
}

fn identities() -> HashMap<String, Identity> {
    store::read("signin.json").unwrap_or_default()
}

/// The account currently signed in with this provider on this PC, if any.
pub fn identity(provider: Provider) -> Option<Identity> {
    identities().get(provider.key()).cloned()
}

/// Run the whole sign-in: open the browser, wait for the person to finish,
/// and store the result. Returns who signed in.
pub fn sign_in(provider: Provider, cancel: &AtomicBool) -> Result<Identity, String> {
    let (client_id, secret) = client(provider).ok_or_else(|| format!("{} sign-in has not been set up yet. See Settings → Sign-in setup.", provider.label()))?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let redirect = provider.redirect(listener.local_addr().map_err(|e| e.to_string())?.port());
    let (state, verifier) = (random_text(16), random_text(48));

    open::that(authorize_link(provider, &client_id, &redirect, &state, &verifier)).map_err(|e| format!("Could not open the browser: {e}"))?;
    let code = wait_for_code(&listener, &state, cancel)?;

    let mut form = vec![("client_id", client_id.as_str()), ("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", redirect.as_str()), ("code_verifier", verifier.as_str())];
    if !secret.is_empty() {
        form.push(("client_secret", secret.as_str()));
    }
    let tokens = token_request(provider, &form)?;
    if tokens["refresh_token"].as_str().is_none() {
        return Err("The provider did not grant lasting access. Try again and accept all the permissions shown.".into());
    }
    remember(provider, &tokens)?;

    let who = match provider {
        Provider::Microsoft => {
            let me = api(provider, "GET", "https://graph.microsoft.com/v1.0/me?$select=displayName,mail,userPrincipalName", None, &[])?;
            Identity { email: me["mail"].as_str().or(me["userPrincipalName"].as_str()).unwrap_or("").to_string(), name: me["displayName"].as_str().unwrap_or("").to_string() }
        }
        Provider::Google => {
            let profile = api(provider, "GET", "https://gmail.googleapis.com/gmail/v1/users/me/profile", None, &[])?;
            Identity { email: profile["emailAddress"].as_str().unwrap_or("").to_string(), name: String::new() }
        }
    };
    let mut all = identities();
    all.insert(provider.key().to_string(), who.clone());
    store::write("signin.json", &all)?;
    Ok(who)
}

pub fn sign_out(provider: Provider) {
    if let Ok(entry) = keyring::Entry::new(KEYCHAIN_SERVICE, provider.key()) {
        let _ = entry.delete_credential();
    }
    if let Some(tokens) = TOKENS.lock().unwrap().as_mut() {
        tokens.remove(&provider);
    }
    let mut all = identities();
    all.remove(provider.key());
    let _ = store::write("signin.json", &all);
}

/// A token that is valid right now, renewing it if it has run out.
fn access_token(provider: Provider, force_renewal: bool) -> Result<String, String> {
    if !force_renewal {
        if let Some((token, until)) = TOKENS.lock().unwrap().as_ref().and_then(|t| t.get(&provider).cloned()) {
            if Instant::now() < until {
                return Ok(token);
            }
        }
    }
    let expired = || format!("Your {} sign-in has ended. Sign in again.", provider.label());
    let (client_id, secret) = client(provider).ok_or_else(expired)?;
    let refresh = keyring::Entry::new(KEYCHAIN_SERVICE, provider.key()).and_then(|entry| entry.get_password()).map_err(|_| expired())?;
    let mut form = vec![("client_id", client_id.as_str()), ("grant_type", "refresh_token"), ("refresh_token", refresh.as_str())];
    if !secret.is_empty() {
        form.push(("client_secret", secret.as_str()));
    }
    let tokens = token_request(provider, &form).map_err(|detail| format!("{} ({detail})", expired()))?;
    remember(provider, &tokens)
}

/// Call the provider's API as the signed-in person. Returns the JSON answer
/// (null when there is none).
pub fn api(provider: Provider, method: &str, url: &str, body: Option<&Value>, headers: &[(&str, &str)]) -> Result<Value, String> {
    let call = |token: &str| {
        let mut request = ureq::request(method, url).set("authorization", &format!("Bearer {token}")).timeout(Duration::from_secs(30));
        for (name, value) in headers {
            request = request.set(name, value);
        }
        match body {
            Some(body) => request.send_json(body),
            None => request.call(),
        }
    };
    let mut result = call(&access_token(provider, false)?);
    if matches!(result, Err(ureq::Error::Status(401, _))) {
        result = call(&access_token(provider, true)?); // the token was withdrawn early: renew once
    }
    match result {
        Ok(response) => Ok(response.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, response)) => {
            let detail: Value = response.into_json().unwrap_or_default();
            let message = detail["error"]["message"].as_str().unwrap_or("no details given");
            Err(match code {
                403 => format!("{} refused this action. Your organisation may need to approve MairiePilot first. ({message})", provider.label()),
                _ => format!("{} answered with an error: {message}", provider.label()),
            })
        }
        Err(_) => Err(format!("Could not reach {}. Check the internet connection.", provider.label())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_the_standard_example() {
        // RFC 7636, appendix B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn the_sign_in_link_carries_everything_the_provider_needs() {
        let link = authorize_link(Provider::Microsoft, "my-app", "http://localhost:5000", "st8", "verifier");
        assert!(link.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=my-app&response_type=code"));
        assert!(link.contains("redirect_uri=http%3A%2F%2Flocalhost%3A5000"));
        assert!(link.contains("scope=offline_access%20User.Read%20Mail.Read%20Mail.Send%20Calendars.ReadWrite"));
        assert!(link.contains("state=st8") && link.contains("code_challenge_method=S256"));
        assert!(authorize_link(Provider::Google, "g", "http://127.0.0.1:1", "s", "v").contains("access_type=offline"));
    }

    #[test]
    fn an_organisation_that_must_approve_the_app_is_explained() {
        let admin = refusal("access_denied", "AADSTS90094: The grant requires admin permission.");
        assert!(admin.starts_with("Your organisation has to approve MairiePilot once"), "{admin}");
        assert!(refusal("consent_required", "AADSTS65001: The user or administrator has not consented").starts_with("Your organisation"));
        assert!(refusal("invalid_request", "bad scope").starts_with("The provider refused the sign-in: bad scope"));
    }

    #[test]
    fn a_registration_refused_for_personal_accounts_is_recognised() {
        assert!(!page_accepts("<p>unauthorized_client: The client does not exist or is not enabled for consumers.</p>"));
        assert!(!page_accepts("AADSTS700016: Application not found"));
        assert!(page_accepts("<html><title>Sign in to your account</title></html>"));
        assert!(refusal("unauthorized_client", "The client does not exist or is not enabled for consumers").contains("personal accounts"));
    }

    #[test]
    fn reply_parameters_are_decoded() {
        let query = query_of("GET /?code=M.C5%2Fabc%2B1&state=a%20b+c HTTP/1.1");
        assert_eq!(query["code"], "M.C5/abc+1");
        assert_eq!(query["state"], "a b c");
        assert!(query_of("GET /favicon.ico HTTP/1.1").is_empty());
        assert_eq!(decode("100%"), "100%"); // a stray percent sign is kept
    }

    fn browser_returns(port: u16, path: &str) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nhost: localhost\r\n\r\n").as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
    }

    #[test]
    fn the_code_is_accepted_only_with_the_right_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            browser_returns(port, "/favicon.ico");
            browser_returns(port, "/?code=stolen&state=someone-else");
            browser_returns(port, "/?code=good-code&state=expected");
        });
        let code = wait_for_code(&listener, "expected", &AtomicBool::new(false));
        browser.join().unwrap();
        assert_eq!(code.unwrap(), "good-code");
    }

    #[test]
    fn declining_or_cancelling_ends_the_wait() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || browser_returns(port, "/?error=access_denied&state=x"));
        assert!(wait_for_code(&listener, "x", &AtomicBool::new(false)).unwrap_err().starts_with("Sign-in was not completed."));
        browser.join().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        assert_eq!(wait_for_code(&listener, "x", &AtomicBool::new(true)).unwrap_err(), "Sign-in was cancelled.");
    }
}
