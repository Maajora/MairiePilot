//! The assistant's calendar tools in chat: look at the calendar, and add,
//! change or delete events — each change only after the user approves it.
//!
//! The same tools work on whichever calendar the person uses: the town
//! hall's own agenda kept by MairiePilot (the default: nothing leaves the
//! building), the Mac's own calendars, Outlook (Microsoft sign-in) or
//! Google Calendar (Google sign-in).
use crate::calendar::Event;
use crate::oauth::{self, Provider};
use crate::{cloud, mac_calendar, store};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    /// MairiePilot's own agenda (agenda.rs).
    Local,
    Mac,
    Cloud(Provider),
}

impl Source {
    pub fn key(self) -> &'static str {
        match self {
            Source::Local => "local",
            Source::Mac => "mac",
            Source::Cloud(Provider::Microsoft) => "microsoft",
            Source::Cloud(Provider::Google) => "google",
        }
    }
}

/// The calendar chosen in Connections, if it is usable on this PC.
pub fn source() -> Option<Source> {
    match store::settings().calendar_source.as_str() {
        "mac" => mac_calendar::available().then_some(Source::Mac),
        "microsoft" => oauth::identity(Provider::Microsoft).map(|_| Source::Cloud(Provider::Microsoft)),
        "google" => oauth::identity(Provider::Google).map(|_| Source::Cloud(Provider::Google)),
        _ => Some(Source::Local),
    }
}

/// True when the assistant may use the calendar in chat. The town hall's
/// own agenda is always available; an outside calendar once it is enabled.
pub fn ready() -> bool {
    match source() {
        Some(Source::Local) => true,
        Some(_) => store::settings().calendar_enabled,
        None => false,
    }
}

/// Add one event to the person's calendar.
pub fn create(event: &Event) -> Result<Value, String> {
    match source().ok_or("No calendar is connected. Choose one on the Connections page.")? {
        Source::Local => crate::agenda::tool_create(event, ""),
        Source::Mac => mac_calendar::create_event(event),
        // Say which calendar it went to, as the Mac's does.
        Source::Cloud(provider) => cloud::create_event(provider, event).map(|mut created| {
            created["calendar"] = json!(if provider == Provider::Microsoft { "Outlook" } else { "Google Calendar" });
            created
        }),
    }
}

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
                "weekly": { "type": "boolean", "description": "True if the event repeats every week." },
                "agenda": text("Which of the town hall's agendas it belongs to, when the town hall agenda is used: council, desk (front desk and office hours), registry (civil registry: weddings, births…), halls (community hall bookings) or technical (technical services).")
            }, "required": ["title", "date"] }),
        ),
        tool(
            "calendar_update_event",
            "Change an existing event: its title, day, times, place or notes. Give only what changes; when moving an event give both the new start and the new end. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "id": text("The event's id, from calendar_list_events."),
                "occurrence": text("The event's current start exactly as listed (YYYY-MM-DD HH:MM)."),
                "title": text("New title."),
                "date": text("New day, YYYY-MM-DD."),
                "start": text("New start time, HH:MM."),
                "end": text("New end time, HH:MM."),
                "location": text("New place."),
                "notes": text("New notes."),
                "agenda": text("New agenda (town hall agenda only).")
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
    // Check what was asked before touching any calendar.
    let request = match name {
        "calendar_list_events" => {
            text_arg(args, "from").ok_or("A first day is required.")?;
            None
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
            Some(event)
        }
        "calendar_update_event" | "calendar_delete_event" => {
            text_arg(args, "id").ok_or("An event id is required; list the events first.")?;
            None
        }
        other => return Err(format!("Unknown tool {other}")),
    };
    let source = source().ok_or("No calendar is connected.")?;
    match (name, source) {
        ("calendar_list_events", _) => {
            let from = text_arg(args, "from").unwrap_or("");
            let to = text_arg(args, "to").unwrap_or(from);
            let events = match source {
                Source::Local => crate::agenda::tool_list(from, to)?,
                Source::Mac => mac_calendar::list_events(from, to)?,
                Source::Cloud(provider) => cloud::list_events(provider, from, to)?,
            };
            Ok(json!({ "count": events.as_array().map_or(0, Vec::len), "events": events }))
        }
        ("calendar_create_event", Source::Local) => crate::agenda::tool_create(&request.expect("checked above"), text_arg(args, "agenda").unwrap_or("")),
        ("calendar_create_event", _) => create(&request.expect("checked above")),
        ("calendar_update_event", Source::Local) => crate::agenda::tool_update(args),
        ("calendar_delete_event", Source::Local) => crate::agenda::tool_delete(args),
        ("calendar_update_event", Source::Mac) => mac_calendar::update_event(args),
        ("calendar_update_event", Source::Cloud(provider)) => cloud::update_event(provider, args),
        ("calendar_delete_event", Source::Mac) => mac_calendar::delete_event(args),
        (_, Source::Cloud(provider)) => cloud::delete_event(provider, text_arg(args, "id").unwrap_or("")),
        _ => Err(format!("Unknown tool {name}")),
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
    fn a_badly_formed_request_is_refused_before_reaching_any_calendar() {
        let error = run_tool("calendar_create_event", &json!({ "title": "Dentist", "date": "next friday" })).unwrap_err();
        assert!(error.contains("date must look like"), "{error}");
        assert!(run_tool("calendar_delete_event", &json!({})).unwrap_err().contains("id is required"));
        assert!(run_tool("calendar_list_events", &json!({})).unwrap_err().contains("first day"));
    }
}
