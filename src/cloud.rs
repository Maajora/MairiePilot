//! Mail and calendar through the provider's own service, for people signed in
//! with Microsoft (Outlook, Microsoft 365 — Microsoft Graph) or Google (Gmail,
//! Google Calendar). The rest of the app sees the same `Mail` and calendar
//! events whichever way they arrive.
use crate::calendar::Event;
use crate::mail::{self, Mail};
use crate::oauth::{self, encode, Provider};
use base64::Engine;
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

const GRAPH: &str = "https://graph.microsoft.com/v1.0";
const GMAIL: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const GCAL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary";
const STAMP: &str = "%Y-%m-%d %H:%M";

/// This computer's time zone by its standard name, e.g. "Europe/Paris".
fn zone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into())
}

/// A number that identifies a message in lists, derived from the provider's id.
fn uid_of(remote_id: &str) -> u32 {
    remote_id.bytes().fold(2166136261u32, |hash, byte| (hash ^ byte as u32).wrapping_mul(16777619))
}

/// "2026-11-12T08:30:00Z" (or with an offset) → local "2026-11-12 09:30".
fn local_stamp(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339).map(|d| d.with_timezone(&chrono::Local).format(STAMP).to_string()).unwrap_or_default()
}

// ------------------------------------------------------------------ mail

fn mail_from_graph(item: &Value) -> Option<Mail> {
    let id = item["id"].as_str()?;
    let body: String = mail::tidy(item["body"]["content"].as_str().unwrap_or("")).chars().take(mail::BODY_LIMIT).collect();
    Some(Mail {
        uid: uid_of(id),
        remote_id: id.to_string(),
        from_name: item["from"]["emailAddress"]["name"].as_str().unwrap_or("").to_string(),
        from_email: item["from"]["emailAddress"]["address"].as_str().unwrap_or("").to_string(),
        subject: item["subject"].as_str().unwrap_or("").to_string(),
        date: local_stamp(item["receivedDateTime"].as_str().unwrap_or("")),
        body,
        ..Default::default()
    })
}

/// The newest messages of the inbox. Reading does not mark anything as read.
pub fn fetch_mail(provider: Provider, known: &[Mail], limit: u32) -> Result<Vec<Mail>, String> {
    let mut mails: Vec<Mail> = match provider {
        Provider::Microsoft => {
            let url = format!("{GRAPH}/me/mailFolders/inbox/messages?$top={limit}&$select=id,subject,from,receivedDateTime,body&$orderby=receivedDateTime%20desc");
            // Ask for the text of each message rather than its HTML.
            let page = oauth::api(provider, "GET", &url, None, &[("Prefer", "outlook.body-content-type=\"text\"")])?;
            page["value"].as_array().map(|items| items.iter().filter_map(mail_from_graph).collect()).unwrap_or_default()
        }
        Provider::Google => {
            let listing = oauth::api(provider, "GET", &format!("{GMAIL}/messages?labelIds=INBOX&maxResults={limit}"), None, &[])?;
            let mut mails = Vec::new();
            for entry in listing["messages"].as_array().cloned().unwrap_or_default() {
                let Some(id) = entry["id"].as_str() else { continue };
                if let Some(seen) = known.iter().find(|m| m.remote_id == id) {
                    mails.push(seen.clone());
                    continue;
                }
                // The full original message, which the normal mail reader understands.
                let message = oauth::api(provider, "GET", &format!("{GMAIL}/messages/{id}?format=raw"), None, &[])?;
                let raw = base64::engine::general_purpose::URL_SAFE.decode(message["raw"].as_str().unwrap_or("")).or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(message["raw"].as_str().unwrap_or(""))).unwrap_or_default();
                if let Some(mut parsed) = mail::parse(uid_of(id), &raw) {
                    parsed.remote_id = id.to_string();
                    parsed.thread_id = message["threadId"].as_str().unwrap_or("").to_string();
                    mails.push(parsed);
                }
            }
            mails
        }
    };
    // Keep what the model already wrote about messages seen before.
    for item in mails.iter_mut() {
        if let Some(seen) = known.iter().find(|m| m.remote_id == item.remote_id) {
            item.summary = seen.summary.clone();
            item.needs_reply = seen.needs_reply;
            item.replied = seen.replied;
        }
    }
    mails.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(mails)
}

/// Send a reply the user has approved, in the same conversation as the original.
pub fn send_reply(provider: Provider, account: &mail::Account, original: &Mail, body: &str) -> Result<(), String> {
    match provider {
        Provider::Microsoft => {
            // Create the reply as a draft (this keeps the thread), put the
            // approved text in it, then send it.
            let draft = oauth::api(provider, "POST", &format!("{GRAPH}/me/messages/{}/createReply", original.remote_id), Some(&json!({})), &[])?;
            let draft_id = draft["id"].as_str().ok_or("Outlook did not create the reply.")?;
            oauth::api(provider, "PATCH", &format!("{GRAPH}/me/messages/{draft_id}"), Some(&json!({ "body": { "contentType": "Text", "content": body } })), &[])?;
            oauth::api(provider, "POST", &format!("{GRAPH}/me/messages/{draft_id}/send"), Some(&json!({})), &[])?;
        }
        Provider::Google => {
            let message = mail::build_reply(account, original, body)?;
            let mut request = json!({ "raw": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(message.formatted()) });
            if !original.thread_id.is_empty() {
                request["threadId"] = json!(original.thread_id);
            }
            oauth::api(provider, "POST", &format!("{GMAIL}/messages/send"), Some(&request), &[])?;
        }
    }
    Ok(())
}

// -------------------------------------------------------------- calendar

fn parse_stamp(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text.trim(), STAMP).ok()
}

/// Local date and time → the form Google wants, with this zone's offset.
fn with_offset(moment: NaiveDateTime) -> String {
    chrono::Local.from_local_datetime(&moment).earliest().map(|d| d.to_rfc3339()).unwrap_or_else(|| format!("{}Z", moment.format("%Y-%m-%dT%H:%M:%S")))
}

/// When an event starts and ends: None for the times means all day.
struct Slot {
    date: NaiveDate,
    times: Option<(NaiveDateTime, NaiveDateTime)>,
}

fn slot_of(event: &Event) -> Result<Slot, String> {
    let date = NaiveDate::parse_from_str(event.date.trim(), "%Y-%m-%d").map_err(|_| "The date must look like 2026-11-16.".to_string())?;
    if event.start.trim().is_empty() {
        return Ok(Slot { date, times: None });
    }
    let clock = |text: &str| chrono::NaiveTime::parse_from_str(text.trim(), "%H:%M").ok();
    let start = date.and_time(clock(&event.start).ok_or("The start time must look like 08:30.")?);
    // Without a usable end time, assume one hour.
    let end = clock(&event.end).map(|t| date.and_time(t)).filter(|end| *end > start).unwrap_or(start + chrono::Duration::hours(1));
    Ok(Slot { date, times: Some((start, end)) })
}

fn graph_times(slot: &Slot) -> Value {
    let zone = zone();
    let moment = |m: NaiveDateTime| json!({ "dateTime": m.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": zone });
    match slot.times {
        Some((start, end)) => json!({ "isAllDay": false, "start": moment(start), "end": moment(end) }),
        None => {
            let midnight = slot.date.and_hms_opt(0, 0, 0).unwrap();
            json!({ "isAllDay": true, "start": moment(midnight), "end": moment(midnight + chrono::Duration::days(1)) })
        }
    }
}

fn google_times(slot: &Slot) -> Value {
    match slot.times {
        Some((start, end)) => json!({ "start": { "dateTime": with_offset(start), "timeZone": zone() }, "end": { "dateTime": with_offset(end), "timeZone": zone() } }),
        None => json!({ "start": { "date": slot.date.to_string() }, "end": { "date": (slot.date + chrono::Duration::days(1)).to_string() } }),
    }
}

fn merge(target: &mut Value, extra: Value) {
    if let (Some(target), Some(extra)) = (target.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
}

fn event_from_graph(item: &Value) -> Value {
    // With the time-zone preference set, Graph answers in local time: "2026-11-16T08:30:00.0000000".
    let stamp = |field: &str| item[field]["dateTime"].as_str().map(|t| t.chars().take(16).collect::<String>().replace('T', " ")).unwrap_or_default();
    json!({
        "id": item["id"], "title": item["subject"], "start": stamp("start"), "end": stamp("end"),
        "allDay": item["isAllDay"], "location": item["location"]["displayName"],
    })
}

fn event_from_google(item: &Value) -> Value {
    let all_day = item["start"]["date"].is_string();
    let stamp = |field: &str| match item[field]["dateTime"].as_str() {
        Some(moment) => local_stamp(moment),
        None => format!("{} 00:00", item[field]["date"].as_str().unwrap_or("")),
    };
    json!({ "id": item["id"], "title": item["summary"], "start": stamp("start"), "end": stamp("end"), "allDay": all_day, "location": item["location"] })
}

/// Events between two local days (inclusive); repeating events appear once per occurrence.
pub fn list_events(provider: Provider, from: &str, to: &str) -> Result<Value, String> {
    let day = |text: &str| NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map_err(|_| "Dates must look like 2026-11-16.".to_string());
    let (start, end) = (day(from)?.and_hms_opt(0, 0, 0).unwrap(), day(to)?.and_hms_opt(23, 59, 59).unwrap());
    let events: Vec<Value> = match provider {
        Provider::Microsoft => {
            let url = format!(
                "{GRAPH}/me/calendarView?startDateTime={}&endDateTime={}&$top=200&$orderby=start/dateTime&$select=id,subject,start,end,isAllDay,location",
                encode(&with_offset(start)),
                encode(&with_offset(end))
            );
            let page = oauth::api(provider, "GET", &url, None, &[("Prefer", &format!("outlook.timezone=\"{}\"", zone()))])?;
            page["value"].as_array().map(|items| items.iter().map(event_from_graph).collect()).unwrap_or_default()
        }
        Provider::Google => {
            let url = format!("{GCAL}/events?timeMin={}&timeMax={}&singleEvents=true&orderBy=startTime&maxResults=200", encode(&with_offset(start)), encode(&with_offset(end)));
            let page = oauth::api(provider, "GET", &url, None, &[])?;
            page["items"].as_array().map(|items| items.iter().map(event_from_google).collect()).unwrap_or_default()
        }
    };
    Ok(json!(events))
}

pub fn create_event(provider: Provider, event: &Event) -> Result<Value, String> {
    let slot = slot_of(event)?;
    match provider {
        Provider::Microsoft => {
            let mut body = json!({ "subject": event.title, "body": { "contentType": "Text", "content": event.notes }, "location": { "displayName": event.location } });
            merge(&mut body, graph_times(&slot));
            if event.weekly {
                let weekday = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"][slot.date.weekday().num_days_from_monday() as usize];
                body["recurrence"] = json!({
                    "pattern": { "type": "weekly", "interval": 1, "daysOfWeek": [weekday] },
                    "range": { "type": "noEnd", "startDate": slot.date.to_string() }
                });
            }
            Ok(event_from_graph(&oauth::api(provider, "POST", &format!("{GRAPH}/me/events"), Some(&body), &[("Prefer", &format!("outlook.timezone=\"{}\"", zone()))])?))
        }
        Provider::Google => {
            let mut body = json!({ "summary": event.title, "description": event.notes, "location": event.location });
            merge(&mut body, google_times(&slot));
            if event.weekly {
                body["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
            }
            Ok(event_from_google(&oauth::api(provider, "POST", &format!("{GCAL}/events"), Some(&body), &[])?))
        }
    }
}

/// Change an event. `args` holds its id, its current start ("occurrence",
/// as listed) and only the fields that change.
pub fn update_event(provider: Provider, args: &Value) -> Result<Value, String> {
    let id = args["id"].as_str().ok_or("An event id is required.")?;
    let text = |key: &str| args[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let mut changes = match provider {
        Provider::Microsoft => {
            let mut c = json!({});
            if let Some(title) = text("title") { c["subject"] = json!(title); }
            if let Some(place) = args["location"].as_str() { c["location"] = json!({ "displayName": place }); }
            if let Some(notes) = args["notes"].as_str() { c["body"] = json!({ "contentType": "Text", "content": notes }); }
            c
        }
        Provider::Google => {
            let mut c = json!({});
            if let Some(title) = text("title") { c["summary"] = json!(title); }
            if let Some(place) = args["location"].as_str() { c["location"] = json!(place); }
            if let Some(notes) = args["notes"].as_str() { c["description"] = json!(notes); }
            c
        }
    };
    if text("date").is_some() || text("start").is_some() || text("end").is_some() {
        // Moving an event: start from where it is now. Without a new end
        // time it lasts one hour.
        let now_start = text("occurrence").and_then(parse_stamp).ok_or("The event's current start is required to move it; list the events first.")?;
        let moved = Event {
            date: text("date").map(String::from).unwrap_or_else(|| now_start.format("%Y-%m-%d").to_string()),
            start: text("start").map(String::from).unwrap_or_else(|| now_start.format("%H:%M").to_string()),
            end: text("end").unwrap_or("").to_string(),
            ..Default::default()
        };
        let slot = slot_of(&moved)?;
        merge(&mut changes, if provider == Provider::Microsoft { graph_times(&slot) } else { google_times(&slot) });
    }
    match provider {
        Provider::Microsoft => Ok(event_from_graph(&oauth::api(provider, "PATCH", &format!("{GRAPH}/me/events/{id}"), Some(&changes), &[("Prefer", &format!("outlook.timezone=\"{}\"", zone()))])?)),
        Provider::Google => Ok(event_from_google(&oauth::api(provider, "PATCH", &format!("{GCAL}/events/{}", encode(id)), Some(&changes), &[])?)),
    }
}

pub fn delete_event(provider: Provider, id: &str) -> Result<Value, String> {
    match provider {
        Provider::Microsoft => oauth::api(provider, "DELETE", &format!("{GRAPH}/me/events/{id}"), None, &[])?,
        Provider::Google => oauth::api(provider, "DELETE", &format!("{GCAL}/events/{}", encode(id)), None, &[])?,
    };
    Ok(json!({ "deleted": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outlook_message_becomes_a_mail() {
        let item = json!({
            "id": "AAMkAD=", "subject": "Budget Q4", "receivedDateTime": "2026-11-12T08:30:00Z",
            "from": { "emailAddress": { "name": "Karim Haddad", "address": "karim@example.org" } },
            "body": { "contentType": "text", "content": "Hello,\r\n\r\n\r\n\r\nCan we meet Thursday?\r\n" }
        });
        let mail = mail_from_graph(&item).unwrap();
        assert_eq!((mail.remote_id.as_str(), mail.from_name.as_str(), mail.from_email.as_str()), ("AAMkAD=", "Karim Haddad", "karim@example.org"));
        assert_eq!(mail.body, "Hello,\n\nCan we meet Thursday?");
        assert_eq!(mail.uid, uid_of("AAMkAD="));
        assert_eq!(mail.date.len(), 16);
        assert!(mail_from_graph(&json!({ "subject": "no id" })).is_none());
    }

    #[test]
    fn message_numbers_are_stable_and_distinct() {
        assert_eq!(uid_of("abc"), uid_of("abc"));
        assert_ne!(uid_of("abc"), uid_of("abd"));
    }

    fn lesson() -> Event {
        Event { title: "Maths".into(), date: "2026-11-16".into(), start: "08:30".into(), end: "10:00".into(), ..Default::default() }
    }

    #[test]
    fn timed_and_all_day_events_are_written_for_outlook() {
        let timed = graph_times(&slot_of(&lesson()).unwrap());
        assert_eq!(timed["start"]["dateTime"], "2026-11-16T08:30:00");
        assert_eq!(timed["end"]["dateTime"], "2026-11-16T10:00:00");
        assert_eq!(timed["isAllDay"], false);
        let all_day = graph_times(&slot_of(&Event { start: String::new(), ..lesson() }).unwrap());
        assert_eq!((all_day["isAllDay"].clone(), all_day["end"]["dateTime"].clone()), (json!(true), json!("2026-11-17T00:00:00")));
    }

    #[test]
    fn timed_and_all_day_events_are_written_for_google() {
        let timed = google_times(&slot_of(&lesson()).unwrap());
        assert!(timed["start"]["dateTime"].as_str().unwrap().starts_with("2026-11-16T08:30:00"));
        let all_day = google_times(&slot_of(&Event { start: String::new(), ..lesson() }).unwrap());
        assert_eq!((all_day["start"]["date"].clone(), all_day["end"]["date"].clone()), (json!("2026-11-16"), json!("2026-11-17")));
    }

    #[test]
    fn a_missing_or_backwards_end_time_becomes_one_hour() {
        let slot = slot_of(&Event { end: "07:00".into(), ..lesson() }).unwrap();
        let (start, end) = slot.times.unwrap();
        assert_eq!((end - start).num_minutes(), 60);
        assert!(slot_of(&Event { date: "Monday".into(), ..lesson() }).is_err());
    }

    #[test]
    fn provider_events_are_listed_in_one_common_shape() {
        let outlook = event_from_graph(&json!({ "id": "1", "subject": "Maths", "isAllDay": false, "start": { "dateTime": "2026-11-16T08:30:00.0000000" }, "end": { "dateTime": "2026-11-16T10:00:00.0000000" }, "location": { "displayName": "B12" } }));
        assert_eq!(outlook, json!({ "id": "1", "title": "Maths", "start": "2026-11-16 08:30", "end": "2026-11-16 10:00", "allDay": false, "location": "B12" }));
        let google = event_from_google(&json!({ "id": "2", "summary": "Holiday", "start": { "date": "2026-12-24" }, "end": { "date": "2026-12-25" } }));
        assert_eq!((google["start"].clone(), google["allDay"].clone()), (json!("2026-12-24 00:00"), json!(true)));
    }
}
