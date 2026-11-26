//! The town hall's own agenda: meetings, office hours, weddings, hall
//! bookings, work by the technical services.
//!
//! It is kept in a JSON file in the data folder of the computer that holds
//! it — the organisation's server when there is one — and nowhere else. A PC
//! signed in to the server reads and writes it through the server, so the
//! whole team sees one agenda.
//!
//! The screen is ui/agenda_view.rs; the assistant's calendar tools use this
//! agenda when no outside calendar is chosen (see calendar_tools.rs).
use crate::{org, store};
use chrono::{Datelike, Duration, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

const FILE: &str = "agenda.json";

/// The agendas an entry can belong to, each with its colours:
/// (id, name, fill, bar, text).
pub const AGENDAS: [(&str, &str, [u8; 3], [u8; 3], [u8; 3]); 5] = [
    ("council", "Council & elected officials", [0xe1, 0xea, 0xf7], [0x37, 0x65, 0xa8], [0x1e, 0x3a, 0x66]),
    ("desk", "Front desk & office hours", [0xea, 0xe4, 0xf6], [0x6b, 0x56, 0xa8], [0x3e, 0x2f, 0x6e]),
    ("registry", "Civil registry", [0xf7, 0xe1, 0xe6], [0xb0, 0x44, 0x67], [0x6e, 0x22, 0x38]),
    ("halls", "Community halls", [0xfb, 0xeb, 0xd5], [0xc2, 0x7a, 0x1e], [0x6b, 0x42, 0x10]),
    ("technical", "Technical services", [0xdd, 0xef, 0xe4], [0x2d, 0x6a, 0x4f], [0x1d, 0x46, 0x33]),
];

/// The agenda with this id, or the front desk's for an unknown one.
pub fn agenda(id: &str) -> (&'static str, &'static str, [u8; 3], [u8; 3], [u8; 3]) {
    AGENDAS.iter().copied().find(|a| a.0 == id).unwrap_or(AGENDAS[1])
}

/// Find an agenda from what the assistant or a person wrote: its id, or a
/// word of its name in English or French.
pub fn agenda_from_words(text: &str) -> Option<&'static str> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    let words: [(&str, &[&str]); 5] = [
        ("council", &["council", "conseil", "élu", "elu", "maire", "mayor", "commission"]),
        ("desk", &["desk", "accueil", "permanence", "office", "secrétariat", "secretariat"]),
        ("registry", &["registry", "état civil", "etat civil", "mariage", "wedding", "pacs", "naissance", "birth", "décès"]),
        ("halls", &["hall", "salle", "location", "booking", "réservation"]),
        ("technical", &["technical", "technique", "travaux", "works", "voirie", "atelier"]),
    ];
    words.iter().find(|(id, keys)| *id == text || keys.iter().any(|k| text.contains(k))).map(|(id, _)| *id)
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    /// YYYY-MM-DD; for a weekly entry, the first day.
    pub date: String,
    /// HH:MM, or empty for an all-day entry.
    pub start: String,
    pub end: String,
    pub location: String,
    pub notes: String,
    /// One of the ids in AGENDAS.
    pub agenda: String,
    pub weekly: bool,
    /// Who added it, when known.
    pub author: String,
}

pub fn parse_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// "9:30", "09:30" and "9h30" are all read as 09:30; "9h" as 09:00.
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_lowercase().replace('h', ":");
    let text = if text.ends_with(':') { format!("{text}00") } else { text };
    NaiveTime::parse_from_str(&text, "%H:%M").ok()
}

impl Entry {
    /// What is wrong with this entry, if anything, in words for the user.
    pub fn problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            return Some("Give it a title.");
        }
        if parse_date(&self.date).is_none() {
            return Some("The date must look like 2026-11-26.");
        }
        let start = self.start.trim();
        let end = self.end.trim();
        if start.is_empty() {
            return if end.is_empty() { None } else { Some("Give a start time too, or leave both empty for all day.") };
        }
        let Some(start) = parse_time(start) else { return Some("The start must look like 09:30.") };
        if end.is_empty() {
            return None;
        }
        match parse_time(end) {
            None => Some("The end must look like 10:30."),
            Some(end) if end <= start => Some("The end must come after the start."),
            Some(_) => None,
        }
    }

    /// Start and end as minutes after midnight; None for an all-day entry.
    /// With no end, one hour is assumed.
    pub fn minutes(&self) -> Option<(u32, u32)> {
        use chrono::Timelike;
        let start = parse_time(&self.start)?;
        let start = start.hour() * 60 + start.minute();
        let end = parse_time(&self.end).map(|t| t.hour() * 60 + t.minute()).filter(|end| *end > start).unwrap_or((start + 60).min(24 * 60));
        Some((start, end))
    }

    /// Tidy what was typed: times as HH:MM, a known agenda.
    pub fn normalised(mut self) -> Entry {
        self.title = self.title.trim().to_string();
        self.date = self.date.trim().to_string();
        if let Some(t) = parse_time(&self.start) {
            self.start = t.format("%H:%M").to_string();
        } else {
            self.start.clear();
        }
        if let (Some(t), false) = (parse_time(&self.end), self.start.is_empty()) {
            self.end = t.format("%H:%M").to_string();
        } else {
            self.end.clear();
        }
        if !AGENDAS.iter().any(|a| a.0 == self.agenda) {
            self.agenda = agenda_from_words(&self.agenda).unwrap_or("desk").to_string();
        }
        self
    }

    /// The days this entry falls on between `from` and `to`, inclusive.
    pub fn days_between(&self, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        let Some(first) = parse_date(&self.date) else { return Vec::new() };
        if !self.weekly {
            return if first >= from && first <= to { vec![first] } else { Vec::new() };
        }
        let mut day = first;
        if day < from {
            let weeks = (from - day).num_days().div_euclid(7);
            day += Duration::weeks(weeks);
            if day < from {
                day += Duration::weeks(1);
            }
        }
        let mut days = Vec::new();
        while day <= to {
            days.push(day);
            day += Duration::weeks(1);
        }
        days
    }
}

/// One occurrence of an entry on a given day, as shown on the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub entry: Entry,
    pub day: NaiveDate,
}

pub fn occurrences(entries: &[Entry], from: NaiveDate, to: NaiveDate) -> Vec<Occurrence> {
    let mut found: Vec<Occurrence> = entries.iter().flat_map(|entry| entry.days_between(from, to).into_iter().map(|day| Occurrence { entry: entry.clone(), day })).collect();
    found.sort_by(|a, b| (a.day, &a.entry.start, &a.entry.title).cmp(&(b.day, &b.entry.start, &b.entry.title)));
    found
}

// ---- storage on this computer

static LOCK: Mutex<()> = Mutex::new(());

fn load_all() -> Vec<Entry> {
    store::read(FILE).unwrap_or_default()
}

fn local_list(from: NaiveDate, to: NaiveDate) -> Vec<Entry> {
    let _guard = LOCK.lock().unwrap();
    load_all().into_iter().filter(|e| !e.days_between(from, to).is_empty()).collect()
}

fn local_save(entry: Entry, author: &str) -> Result<Entry, String> {
    let mut entry = entry.normalised();
    if let Some(problem) = entry.problem() {
        return Err(problem.to_string());
    }
    let _guard = LOCK.lock().unwrap();
    let mut all = load_all();
    if entry.id.is_empty() {
        entry.id = format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff);
        entry.author = author.to_string();
        all.push(entry.clone());
    } else {
        let existing = all.iter_mut().find(|e| e.id == entry.id).ok_or("This entry is no longer in the agenda.")?;
        entry.author = existing.author.clone();
        *existing = entry.clone();
    }
    store::write(FILE, &all)?;
    Ok(entry)
}

fn local_delete(id: &str) -> Result<Entry, String> {
    let _guard = LOCK.lock().unwrap();
    let mut all = load_all();
    let index = all.iter().position(|e| e.id == id).ok_or("This entry is no longer in the agenda.")?;
    let removed = all.remove(index);
    store::write(FILE, &all)?;
    Ok(removed)
}

// ---- the same, wherever the agenda is kept

fn day_range(from: NaiveDate, to: NaiveDate) -> String {
    format!("from={}&to={}", from.format("%Y-%m-%d"), to.format("%Y-%m-%d"))
}

/// Entries with at least one day between `from` and `to`.
pub fn list(from: NaiveDate, to: NaiveDate) -> Result<Vec<Entry>, String> {
    if store::settings().remote() {
        let value = org::call("GET", &format!("/localpilot/agenda?{}", day_range(from, to)), None)?;
        serde_json::from_value(value).map_err(|_| "The organisation's server sent an answer this version does not understand.".to_string())
    } else {
        Ok(local_list(from, to))
    }
}

/// Add an entry (empty id) or replace one. Returns it as saved.
pub fn save(entry: &Entry) -> Result<Entry, String> {
    let settings = store::settings();
    if settings.remote() {
        let value = org::call("POST", "/localpilot/agenda", serde_json::to_value(entry).ok().as_ref())?;
        serde_json::from_value(value).map_err(|_| "The organisation's server sent an answer this version does not understand.".to_string())
    } else {
        local_save(entry.clone(), &settings.account_name)
    }
}

pub fn delete(id: &str) -> Result<Entry, String> {
    if store::settings().remote() {
        let value = org::call("POST", "/localpilot/agenda/delete", Some(&json!({ "id": id })))?;
        serde_json::from_value(value).map_err(|_| "The organisation's server sent an answer this version does not understand.".to_string())
    } else {
        local_delete(id)
    }
}

/// The server's side of the network routes in share.rs.
pub fn serve(method: &str, target: &str, author: &str, body: &Value) -> Result<Value, String> {
    let to_json = |value: Result<Value, serde_json::Error>| value.map_err(|e| e.to_string());
    match method {
        "GET" => {
            let value = |name: &str| target.split(['?', '&']).find_map(|part| part.strip_prefix(&format!("{name}="))).and_then(parse_date);
            let (from, to) = (value("from").ok_or("A first day is required.")?, value("to").ok_or("A last day is required.")?);
            to_json(serde_json::to_value(local_list(from, to)))
        }
        _ if target.starts_with("/localpilot/agenda/delete") => to_json(serde_json::to_value(local_delete(body["id"].as_str().unwrap_or(""))?)),
        _ => {
            let entry: Entry = serde_json::from_value(body.clone()).map_err(|_| "That entry could not be read.".to_string())?;
            to_json(serde_json::to_value(local_save(entry, author)?))
        }
    }
}

/// Monday of the week holding `day`.
pub fn week_start(day: NaiveDate) -> NaiveDate {
    day - Duration::days(day.weekday().num_days_from_monday() as i64)
}

// ---- the assistant's calendar tools, on this agenda

fn as_tool_event(o: &Occurrence) -> Value {
    let day = o.day.format("%Y-%m-%d");
    let (start, end) = if o.entry.start.is_empty() { (format!("{day}"), format!("{day}")) } else { (format!("{day} {}", o.entry.start), format!("{day} {}", if o.entry.end.is_empty() { &o.entry.start } else { &o.entry.end })) };
    json!({ "id": o.entry.id, "title": o.entry.title, "start": start, "end": end, "all_day": o.entry.start.is_empty(), "location": o.entry.location, "notes": o.entry.notes, "calendar": agenda(&o.entry.agenda).1, "weekly": o.entry.weekly })
}

pub fn tool_list(from: &str, to: &str) -> Result<Value, String> {
    let from = parse_date(from).ok_or("Dates must look like 2026-11-16.")?;
    let to = parse_date(to).ok_or("Dates must look like 2026-11-16.")?;
    let entries = list(from, to)?;
    Ok(json!(occurrences(&entries, from, to).iter().map(as_tool_event).collect::<Vec<_>>()))
}

pub fn tool_create(event: &crate::calendar::Event, agenda_words: &str) -> Result<Value, String> {
    let entry = Entry {
        title: event.title.clone(),
        date: event.date.clone(),
        start: event.start.clone(),
        end: event.end.clone(),
        location: event.location.clone(),
        notes: event.notes.clone(),
        agenda: agenda_from_words(agenda_words).unwrap_or("desk").to_string(),
        weekly: event.weekly,
        ..Default::default()
    };
    let saved = save(&entry)?;
    let day = parse_date(&saved.date).unwrap_or_default();
    Ok(as_tool_event(&Occurrence { entry: saved, day }))
}

pub fn tool_update(args: &Value) -> Result<Value, String> {
    let id = args["id"].as_str().unwrap_or("");
    // Find the entry: it may be anywhere, so look around the occurrence given.
    let around = args["occurrence"].as_str().and_then(|s| parse_date(s.get(..10).unwrap_or(s))).unwrap_or_else(|| chrono::Local::now().date_naive());
    let entries = list(around - Duration::days(400), around + Duration::days(400))?;
    let mut entry = entries.into_iter().find(|e| e.id == id).ok_or("No entry has this id; list the events first.")?;
    let text = |key: &str| args[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    if let Some(v) = text("title") { entry.title = v; }
    if let Some(v) = text("date") { entry.date = v; }
    if let Some(v) = text("start") { entry.start = v; }
    if let Some(v) = text("end") { entry.end = v; }
    if let Some(v) = text("location") { entry.location = v; }
    if let Some(v) = text("notes") { entry.notes = v; }
    if let Some(v) = text("agenda").and_then(|w| agenda_from_words(&w)) { entry.agenda = v.to_string(); }
    let saved = save(&entry)?;
    let day = parse_date(&saved.date).unwrap_or_default();
    Ok(as_tool_event(&Occurrence { entry: saved, day }))
}

pub fn tool_delete(args: &Value) -> Result<Value, String> {
    let removed = delete(args["id"].as_str().unwrap_or(""))?;
    Ok(json!({ "deleted": true, "event": { "title": removed.title } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        parse_date(text).unwrap()
    }

    fn entry(date: &str, start: &str, end: &str) -> Entry {
        Entry { title: "Conseil".into(), date: date.into(), start: start.into(), end: end.into(), agenda: "council".into(), ..Default::default() }
    }

    #[test]
    fn times_are_read_the_french_way_too_and_checked() {
        assert_eq!(entry("2026-11-26", "9h30", "11h").normalised().start, "09:30");
        assert_eq!(entry("2026-11-26", "9h30", "11h").normalised().end, "11:00");
        assert_eq!(entry("2026-11-26", "14:00", "13:00").problem(), Some("The end must come after the start."));
        assert_eq!(entry("26/11/2026", "14:00", "").problem(), Some("The date must look like 2026-11-26."));
        assert_eq!(entry("2026-11-26", "", "").problem(), None); // all day
        assert_eq!(entry("2026-11-26", "", "10:00").problem(), Some("Give a start time too, or leave both empty for all day."));
    }

    #[test]
    fn an_entry_without_an_end_lasts_an_hour() {
        assert_eq!(entry("2026-11-26", "17:00", "").minutes(), Some((17 * 60, 18 * 60)));
        assert_eq!(entry("2026-11-26", "", "").minutes(), None);
    }

    #[test]
    fn weekly_entries_repeat_inside_the_range_only() {
        let mut lesson = entry("2026-11-02", "18:00", "19:00");
        lesson.weekly = true;
        assert_eq!(lesson.days_between(day("2026-11-23"), day("2026-11-29")), vec![day("2026-11-23")]);
        assert_eq!(lesson.days_between(day("2026-10-01"), day("2026-11-10")), vec![day("2026-11-02"), day("2026-11-09")]);
        let once = entry("2026-11-26", "9:00", "10:00");
        assert!(once.days_between(day("2026-11-27"), day("2026-12-31")).is_empty());
    }

    #[test]
    fn agendas_are_found_from_ordinary_words() {
        assert_eq!(agenda_from_words("Services techniques"), Some("technical"));
        assert_eq!(agenda_from_words("salle des fêtes"), Some("halls"));
        assert_eq!(agenda_from_words("mariage"), Some("registry"));
        assert_eq!(agenda_from_words("council"), Some("council"));
        assert_eq!(agenda_from_words(""), None);
        assert_eq!(entry("2026-11-26", "9:00", "").normalised().agenda, "council");
        let mut unknown = entry("2026-11-26", "9:00", "");
        unknown.agenda = "whatever".into();
        assert_eq!(unknown.normalised().agenda, "desk");
    }

    #[test]
    fn weeks_start_on_monday() {
        assert_eq!(week_start(day("2026-11-26")), day("2026-11-23"));
        assert_eq!(week_start(day("2026-11-23")), day("2026-11-23"));
        assert_eq!(week_start(day("2026-11-29")), day("2026-11-23"));
    }

    #[test]
    fn the_server_answers_listing_requests_and_refuses_bad_ones() {
        assert!(serve("GET", "/localpilot/agenda?from=2026-11-23", "", &Value::Null).unwrap_err().contains("last day"));
        assert!(serve("POST", "/localpilot/agenda", "", &json!({ "title": "" , "date": "2026-11-26" })).unwrap_err().contains("title"));
    }
}
