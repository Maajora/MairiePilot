//! Direct access to the Mac's calendars, through the small `calendar-helper`
//! program shipped inside the app (see packaging/calendar-helper.swift).
//! The Mac's calendar store holds every account set up in the Calendar app —
//! iCloud, Google, Exchange — so this reaches whichever one the user uses.
//!
//! The chat tools built on this are in calendar_tools.rs.
use crate::calendar::Event;
use crate::{hardware::hide_window, store};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The helper sits next to the app's own program inside MairiePilot.app.
fn helper() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("LOCALPILOT_CALENDAR_HELPER") {
        return Some(PathBuf::from(custom)).filter(|p| p.exists());
    }
    let beside = std::env::current_exe().ok()?.parent()?.join("calendar-helper");
    beside.exists().then_some(beside)
}

/// True on a Mac running the installed app.
pub fn available() -> bool {
    cfg!(target_os = "macos") && helper().is_some()
}

fn run(command: &[&str], input: Option<&Value>) -> Result<Value, String> {
    let program = helper().ok_or("Direct calendar access needs the installed MairiePilot app on a Mac.")?;
    let mut process = Command::new(program);
    process.args(command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    hide_window(&mut process);
    let mut child = process.spawn().map_err(|e| format!("Could not reach the calendar: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Some(input) = input {
            let _ = stdin.write_all(input.to_string().as_bytes());
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_slice(&output.stdout).map_err(|_| "The calendar did not answer.".to_string())?;
    match value["error"].as_str() {
        Some(error) => Err(error.to_string()),
        None => Ok(value),
    }
}

/// "granted", "denied" or "undetermined" (never asked).
pub fn access() -> String {
    run(&["status"], None).ok().and_then(|v| v["access"].as_str().map(String::from)).unwrap_or_else(|| "denied".into())
}

/// Show the system's permission question. Returns the resulting access.
pub fn request_access() -> String {
    run(&["request"], None).ok().and_then(|v| v["access"].as_str().map(String::from)).unwrap_or_else(|| "denied".into())
}

/// Names of the calendars that accept new events, and the one the Mac
/// puts new events in when none is chosen.
pub fn writable_calendars() -> Result<(Vec<String>, Option<String>), String> {
    let list = run(&["calendars"], None)?;
    let items = list.as_array().cloned().unwrap_or_default();
    let name = |c: &Value| c["name"].as_str().map(String::from);
    let default = items.iter().find(|c| c["default"].as_bool() == Some(true)).and_then(name);
    let writable = items.iter().filter(|c| c["writable"].as_bool() == Some(true)).filter_map(name).collect();
    Ok((writable, default))
}

/// Events between two local days (inclusive), repeating ones expanded.
pub fn list_events(from: &str, to: &str) -> Result<Value, String> {
    run(&["events", &format!("{from} 00:00"), &format!("{to} 23:59")], None)
}

/// Add one event to the user's chosen calendar.
pub fn create_event(event: &Event) -> Result<Value, String> {
    let mut request = json!({ "title": event.title, "date": event.date, "start": event.start, "end": event.end, "location": event.location, "notes": event.notes, "weekly": event.weekly });
    if let Some(calendar) = Some(store::settings().calendar_name).filter(|name| !name.is_empty()) {
        request["calendar"] = json!(calendar);
    }
    run(&["create"], Some(&request))
}

/// `args` holds the event's id, its current start and the fields to change.
pub fn update_event(args: &Value) -> Result<Value, String> {
    run(&["update"], Some(args))
}

pub fn delete_event(args: &Value) -> Result<Value, String> {
    run(&["delete"], Some(args))
}
