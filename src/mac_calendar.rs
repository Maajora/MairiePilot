//! Direct access to the Mac's calendars, through the small `calendar-helper`
//! program shipped inside the app (see packaging/calendar-helper.swift).
//! The Mac's calendar store holds every account set up in the Calendar app —
//! iCloud, Google, Exchange — so this reaches whichever one the user uses.
//!
//! In chat the assistant gets tools to read the calendar and to add, change
//! or delete events; every change is shown to the user for approval first.
use crate::calendar::Event;
use crate::{hardware::hide_window, store};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The helper sits next to the app's own program inside LocalPilot.app.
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

/// True when the assistant may use the calendar in chat.
pub fn ready() -> bool {
    store::settings().calendar_enabled && available()
}

fn run(command: &[&str], input: Option<&Value>) -> Result<Value, String> {
    let program = helper().ok_or("Direct calendar access needs the installed LocalPilot app on a Mac.")?;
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

/// Names of the calendars that accept new events, the system's default first.
pub fn writable_calendars() -> Result<Vec<String>, String> {
    let list = run(&["calendars"], None)?;
    let mut calendars: Vec<(bool, String)> = list
        .as_array()
        .map(|items| items.iter().filter(|c| c["writable"].as_bool() == Some(true)).filter_map(|c| Some((c["default"].as_bool() == Some(true), c["name"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    calendars.sort_by_key(|(is_default, _)| !*is_default);
    Ok(calendars.into_iter().map(|(_, name)| name).collect())
}

fn chosen_calendar() -> Option<String> {
    Some(store::settings().calendar_name).filter(|name| !name.is_empty())
}

/// Add one event to the user's chosen calendar.
pub fn create(event: &Event) -> Result<Value, String> {
    let mut request = json!({ "title": event.title, "date": event.date, "start": event.start, "end": event.end, "location": event.location, "notes": event.notes, "weekly": event.weekly });
    if let Some(calendar) = chosen_calendar() {
        request["calendar"] = json!(calendar);
    }
    run(&["create"], Some(&request))
}

// ------------------------------------------------------------ chat tools

pub fn needs_approval(tool: &str) -> bool {
    matches!(tool, "calendar_create_event" | "calendar_update_event" | "calendar_delete_event")
}

pub fn tool_definitions() -> Value {
    let tool = |name: &str, description: &str, parameters: Value| json!({ "type": "function", "function": { "name": name, "description": description, "parameters": parameters } });
    let text = |description: &str| json!({ "type": "string", "description": description });
    json!([
        tool(
            "calendar_list_events",
            "List the events in the user's calendar between two dates (inclusive). Use this before changing or deleting an event, to get its id.",
            json!({ "type": "object", "properties": { "from": text("First day, YYYY-MM-DD."), "to": text("Last day, YYYY-MM-DD.") }, "required": ["from", "to"] }),
        ),
        tool(
            "calendar_create_event",
            "Add an event to the user's calendar. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "title": text("What the event is."),
                "date": text("YYYY-MM-DD."),
                "start": text("Start time, HH:MM in 24-hour time. Leave out for an all-day event."),
                "end": text("End time, HH:MM. Leave out if unknown (one hour is assumed)."),
                "location": text("Where, if known."),
                "notes": text("Other details, if any."),
                "weekly": { "type": "boolean", "description": "True if the event repeats every week." }
            }, "required": ["title", "date"] }),
        ),
        tool(
            "calendar_update_event",
            "Change an existing event: its title, day, times, place or notes. Give only what changes. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "id": text("The event's id, from calendar_list_events."),
                "occurrence": text("The event's current start exactly as listed (YYYY-MM-DD HH:MM)."),
                "title": text("New title."),
                "date": text("New day, YYYY-MM-DD."),
                "start": text("New start time, HH:MM."),
                "end": text("New end time, HH:MM."),
                "location": text("New place."),
                "notes": text("New notes.")
            }, "required": ["id", "occurrence"] }),
        ),
        tool(
            "calendar_delete_event",
            "Delete an event from the user's calendar. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "id": text("The event's id, from calendar_list_events."),
                "occurrence": text("The event's start exactly as listed (YYYY-MM-DD HH:MM).")
            }, "required": ["id", "occurrence"] }),
        ),
    ])
}

fn text_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub fn run_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "calendar_list_events" => {
            let from = text_arg(args, "from").ok_or("A first day is required.")?;
            let to = text_arg(args, "to").unwrap_or(from);
            // "to" is inclusive: read up to the end of that day.
            let events = run(&["events", &format!("{from} 00:00"), &format!("{to} 23:59")], None)?;
            Ok(json!({ "count": events.as_array().map_or(0, Vec::len), "events": events }))
        }
        "calendar_create_event" => {
            let event = Event {
                title: text_arg(args, "title").ok_or("A title is required.")?.to_string(),
                date: text_arg(args, "date").ok_or("A date is required.")?.to_string(),
                start: text_arg(args, "start").unwrap_or("").to_string(),
                end: text_arg(args, "end").unwrap_or("").to_string(),
                location: text_arg(args, "location").unwrap_or("").to_string(),
                notes: text_arg(args, "notes").unwrap_or("").to_string(),
                weekly: args["weekly"].as_bool() == Some(true),
            };
            if let Some(problem) = event.problem() {
                return Err(format!("The event {problem}."));
            }
            create(&event)
        }
        "calendar_update_event" | "calendar_delete_event" => {
            text_arg(args, "id").ok_or("An event id is required; list the events first.")?;
            run(&[if name == "calendar_update_event" { "update" } else { "delete" }], Some(args))
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_need_approval() {
        assert!(!needs_approval("calendar_list_events"));
        for tool in ["calendar_create_event", "calendar_update_event", "calendar_delete_event"] {
            assert!(needs_approval(tool));
        }
    }

    #[test]
    fn every_tool_is_described_with_its_required_fields() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["calendar_list_events", "calendar_create_event", "calendar_update_event", "calendar_delete_event"]);
        assert_eq!(tools[1]["function"]["parameters"]["required"], json!(["title", "date"]));
    }

    #[test]
    fn a_badly_formed_event_is_refused_before_reaching_the_calendar() {
        let error = run_tool("calendar_create_event", &json!({ "title": "Dentist", "date": "next friday" })).unwrap_err();
        assert!(error.contains("date must look like"), "{error}");
        assert!(run_tool("calendar_delete_event", &json!({})).unwrap_err().contains("id is required"));
    }
}
