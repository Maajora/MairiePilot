//! Turning what is in a conversation — typically a photo or screenshot of a
//! timetable — into calendar events. The model lists the events, the user
//! checks them, and they are written as a standard .ics file that Apple
//! Calendar, Outlook and Google Calendar all import.
use crate::chat::Message;
use crate::{ollama, store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Event {
    pub title: String,
    /// YYYY-MM-DD
    pub date: String,
    /// HH:MM, or empty for an all-day event.
    pub start: String,
    pub end: String,
    pub location: String,
    pub notes: String,
    /// Repeats every week (a timetable).
    pub weekly: bool,
}

fn parse_date(text: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

fn parse_time(text: &str) -> Option<chrono::NaiveTime> {
    let text = text.trim().to_lowercase().replace('h', ":");
    let text = if text.ends_with(':') { format!("{text}00") } else { text };
    chrono::NaiveTime::parse_from_str(&text, "%H:%M").ok()
}

impl Event {
    /// What is wrong with this event, if anything, in words for the user.
    pub fn problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            Some("needs a title")
        } else if parse_date(&self.date).is_none() {
            Some("date must look like 2026-11-16")
        } else if !self.start.trim().is_empty() && parse_time(&self.start).is_none() {
            Some("start must look like 08:30")
        } else if !self.end.trim().is_empty() && parse_time(&self.end).is_none() {
            Some("end must look like 10:00")
        } else {
            None
        }
    }
}

/// Ask the model for every event in the conversation, images included.
pub fn extract(model: &str, messages: &[Message]) -> Result<Vec<Event>, String> {
    let schema = json!({
        "type": "object",
        "properties": { "events": { "type": "array", "items": {
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "date": { "type": "string", "description": "YYYY-MM-DD" },
                "start": { "type": "string", "description": "HH:MM in 24-hour time, empty if all day" },
                "end": { "type": "string", "description": "HH:MM in 24-hour time, empty if unknown" },
                "location": { "type": "string" },
                "notes": { "type": "string" },
                "weekly": { "type": "boolean" }
            },
            "required": ["title", "date", "start", "end", "location", "notes", "weekly"]
        } } },
        "required": ["events"]
    });
    let mut history: Vec<Value> = messages
        .iter()
        .map(|m| {
            let mut entry = json!({ "role": m.role, "content": m.content });
            if !m.images.is_empty() {
                entry["images"] = json!(m.images);
            }
            entry
        })
        .collect();
    let today = chrono::Local::now();
    history.push(json!({ "role": "user", "content": format!(
        "List every calendar event found in this conversation, including in the images. Today is {}.\n\
         - Copy titles, rooms and teacher or contact names exactly as written; put rooms in \"location\" and other details in \"notes\".\n\
         - Times in 24-hour HH:MM. Leave \"start\" empty for an all-day event.\n\
         - If an event shows only a weekday (a weekly timetable), use the first such day on or after today as \"date\" and set \"weekly\" to true; otherwise \"weekly\" is false.\n\
         - Do not invent events. If something is unreadable, leave it out.",
        today.format("%A %Y-%m-%d")
    ) }));
    let out = ollama::generate_json(model, Value::Array(history), schema, json!({ "temperature": 0.1, "num_ctx": 8192 }))
        .map_err(|e| if e.contains("usable examples") { "The model could not read any events here.".to_string() } else { e })?;
    let events: Vec<Event> = serde_json::from_value(out["events"].clone()).unwrap_or_default();
    Ok(events.into_iter().filter(|e| !e.title.trim().is_empty()).collect())
}

fn escape(text: &str) -> String {
    text.trim().replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\r', "").replace('\n', "\\n")
}

/// The events as an iCalendar file. Times are "floating": the calendar app
/// reads them in the user's own time zone, as written on the timetable.
pub fn to_ics(events: &[Event]) -> String {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut lines = vec!["BEGIN:VCALENDAR".to_string(), "VERSION:2.0".into(), "PRODID:-//Ofloz//MairiePilot//EN".into(), "CALSCALE:GREGORIAN".into()];
    for event in events {
        let Some(date) = parse_date(&event.date) else { continue };
        lines.push("BEGIN:VEVENT".into());
        lines.push(format!("UID:{:016x}@mairiepilot", rand::random::<u64>()));
        lines.push(format!("DTSTAMP:{stamp}"));
        match parse_time(&event.start) {
            Some(start) => {
                // Without an end time, assume one hour.
                let end = parse_time(&event.end).filter(|end| *end > start).unwrap_or(start + chrono::Duration::hours(1));
                lines.push(format!("DTSTART:{}T{}", date.format("%Y%m%d"), start.format("%H%M%S")));
                lines.push(format!("DTEND:{}T{}", date.format("%Y%m%d"), end.format("%H%M%S")));
            }
            None => {
                lines.push(format!("DTSTART;VALUE=DATE:{}", date.format("%Y%m%d")));
                lines.push(format!("DTEND;VALUE=DATE:{}", (date + chrono::Duration::days(1)).format("%Y%m%d")));
            }
        }
        if event.weekly {
            lines.push("RRULE:FREQ=WEEKLY".into());
        }
        lines.push(format!("SUMMARY:{}", escape(&event.title)));
        if !event.location.trim().is_empty() {
            lines.push(format!("LOCATION:{}", escape(&event.location)));
        }
        if !event.notes.trim().is_empty() {
            lines.push(format!("DESCRIPTION:{}", escape(&event.notes)));
        }
        lines.push("END:VEVENT".into());
    }
    lines.push("END:VCALENDAR".into());
    lines.join("\r\n") + "\r\n"
}

/// Write the events to a file in the app's data folder and return its path.
pub fn write_file(events: &[Event]) -> Result<PathBuf, String> {
    let dir = store::file("calendar");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("events-{}.ics", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::write(&path, to_ics(events)).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lesson() -> Event {
        Event { title: "Maths; algebra, part 2".into(), date: "2026-11-16".into(), start: "08:30".into(), end: "10:00".into(), location: "Room B12".into(), notes: "Bring\ncalculator".into(), weekly: true }
    }

    #[test]
    fn a_timed_weekly_event_is_written_correctly() {
        let ics = to_ics(&[lesson()]);
        assert!(ics.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"));
        assert!(ics.contains("DTSTART:20261116T083000\r\n"));
        assert!(ics.contains("DTEND:20261116T100000\r\n"));
        assert!(ics.contains("RRULE:FREQ=WEEKLY\r\n"));
        assert!(ics.contains("SUMMARY:Maths\\; algebra\\, part 2\r\n")); // special characters escaped
        assert!(ics.contains("DESCRIPTION:Bring\\ncalculator\r\n"));
        assert!(ics.contains("LOCATION:Room B12\r\n"));
        assert!(ics.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));
    }

    #[test]
    fn all_day_events_and_missing_end_times() {
        let all_day = Event { title: "Holiday".into(), date: "2026-12-24".into(), ..Default::default() };
        let no_end = Event { title: "Dentist".into(), date: "2026-11-20".into(), start: "14h30".into(), ..Default::default() };
        let ics = to_ics(&[all_day, no_end]);
        assert!(ics.contains("DTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261225"));
        assert!(ics.contains("DTSTART:20261120T143000\r\nDTEND:20261120T153000")); // one hour assumed
        assert!(!ics.contains("RRULE"));
    }

    #[test]
    fn problems_are_explained_and_bad_dates_are_left_out() {
        assert_eq!(lesson().problem(), None);
        let bad = Event { date: "next monday".into(), ..lesson() };
        assert_eq!(bad.problem(), Some("date must look like 2026-11-16"));
        assert_eq!(Event { start: "8 o'clock".into(), ..lesson() }.problem(), Some("start must look like 08:30"));
        assert!(!to_ics(&[bad]).contains("VEVENT"));
    }
}
