//! Conversations, and the engine that answers a message:
//!   1. look up relevant passages in the document folders,
//!   2. let the model call OpenProject tools if that connection is on,
//!   3. stream the answer to the window.
use crate::{calendar_tools, knowledge, ollama, openproject, store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// How many times one answer may go back to the model after using tools.
/// Adding a week of lessons takes one round per event with small models.
const MAX_TOOL_ROUNDS: usize = 40;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Step {
    pub name: String,
    pub ok: bool,
    pub error: String,
    /// What was done, in a few words: which event, when, in which calendar.
    pub detail: String,
}

impl Step {
    pub fn label(&self) -> &str {
        match self.name.as_str() {
            "list_projects" => "Looked up OpenProject projects",
            "list_work_packages" => "Looked up OpenProject work packages",
            "get_work_package" => "Read an OpenProject work package",
            "create_work_package" => "Created an OpenProject work package",
            "add_comment" => "Commented in OpenProject",
            "calendar_list_events" => "Looked at your calendar",
            "calendar_create_event" => "Added an event to your calendar",
            "calendar_update_event" => "Changed an event in your calendar",
            "calendar_delete_event" => "Deleted an event from your calendar",
            other => other,
        }
    }
}

/// How much of one attached document the model is given.
const DOCUMENT_LIMIT: usize = 24_000;

/// A document attached to a message: its name and the text read from it.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Attachment {
    pub name: String,
    pub text: String,
    /// True when the document was longer than the model can take in one go.
    pub truncated: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Message {
    pub role: String,
    pub content: String,
    pub thinking: String,
    /// Documents the answer drew on (full paths).
    pub sources: Vec<String>,
    pub steps: Vec<Step>,
    /// Measured tokens per second.
    pub speed: Option<f64>,
    pub stopped: bool,
    /// Pictures attached to the message, as base64-encoded JPEG.
    pub images: Vec<String>,
    /// Documents attached to the message.
    pub files: Vec<Attachment>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub model: String,
    pub messages: Vec<Message>,
    pub updated_at: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    pub updated_at: String,
}

pub fn list() -> Vec<ChatInfo> {
    let mut chats: Vec<ChatInfo> = store::read("chats/index.json").unwrap_or_default();
    chats.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    chats
}

pub fn load(id: &str) -> Option<Chat> {
    store::read(&format!("chats/{id}.json"))
}

pub fn save(chat: &mut Chat) {
    chat.updated_at = chrono::Utc::now().to_rfc3339();
    let _ = store::write(&format!("chats/{}.json", chat.id), chat);
    let mut index: Vec<ChatInfo> = list().into_iter().filter(|c| c.id != chat.id).collect();
    index.push(ChatInfo { id: chat.id.clone(), title: chat.title.clone(), updated_at: chat.updated_at.clone() });
    let _ = store::write("chats/index.json", &index);
    crate::org::sync_chat(chat);
}

pub fn delete(id: &str) {
    crate::org::sync_chat_deleted(id);
    store::remove(&format!("chats/{id}.json"));
    let index: Vec<ChatInfo> = list().into_iter().filter(|c| c.id != id).collect();
    let _ = store::write("chats/index.json", &index);
}

/// Prepare a picture for the model: scaled down to a size models handle
/// well, transparent areas filled with white, re-encoded as JPEG,
/// base64-encoded.
pub fn prepare_picture(picture: image::DynamicImage) -> Result<String, String> {
    use base64::Engine;
    let picture = if picture.width().max(picture.height()) > 1568 { picture.resize(1568, 1568, image::imageops::FilterType::Triangle) } else { picture };
    // Screenshots can carry transparency (rounded window corners, shadows); JPEG cannot.
    let rgba = picture.to_rgba8();
    let mut flat = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, pixel) in rgba.enumerate_pixels() {
        let alpha = pixel[3] as u32;
        let over_white = |channel: u8| ((channel as u32 * alpha + 255 * (255 - alpha)) / 255) as u8;
        flat.put_pixel(x, y, image::Rgb([over_white(pixel[0]), over_white(pixel[1]), over_white(pixel[2])]));
    }
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(flat).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Read a picture from disk and prepare it for the model.
pub fn prepare_image(path: &Path) -> Result<String, String> {
    let picture = image::open(path).map_err(|_| format!("{} is not an image this app can read (use PNG, JPEG or WebP).", path.file_name().unwrap_or_default().to_string_lossy()))?;
    prepare_picture(picture)
}

/// Read a document from disk for attaching to a message.
pub fn prepare_document(path: &Path) -> Result<Attachment, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    if !knowledge::supported(path) {
        return Err(format!("{name} is not a kind of file this app can read. It reads text, PDF, Word, Excel, PowerPoint and OpenDocument files, and pictures."));
    }
    let text = knowledge::extract_text(path).map_err(|e| format!("{name} could not be read: {e}"))?;
    let clean: String = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    let clean = clean.trim();
    if clean.is_empty() {
        return Err(format!("{name} has no readable text (a scanned document?)."));
    }
    let truncated = clean.chars().count() > DOCUMENT_LIMIT;
    Ok(Attachment { name, text: clean.chars().take(DOCUMENT_LIMIT).collect(), truncated })
}

pub fn new_chat(first_message: &str, model: &str) -> Chat {
    let title: String = first_message.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    Chat { id: format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff), title, model: model.to_string(), ..Default::default() }
}

/// A change the assistant wants to make, waiting for the user's decision.
pub struct Approval {
    pub name: String,
    pub args: Value,
    pub reply: mpsc::Sender<bool>,
}

/// The answer being generated, shared between the engine and the window.
#[derive(Default)]
pub struct Live {
    pub content: String,
    pub thinking: String,
    pub steps: Vec<Step>,
    pub running: Option<String>,
    pub notices: Vec<String>,
    pub approval: Option<Approval>,
    /// Set when the user chose to approve every remaining change in this answer.
    pub approve_rest: bool,
    pub error: Option<String>,
    /// Set when the engine has finished; the finished message, if any.
    pub done: bool,
    pub result: Option<Message>,
}

pub struct Handle {
    pub live: Arc<Mutex<Live>>,
    pub cancel: Arc<AtomicBool>,
}

/// The model's own system prompt (a persona's instructions) must stay in
/// charge, so per-message context is attached to the user's message rather
/// than sent as a system message, which would replace the persona.
fn with_context(text: &str, hits: &[knowledge::Hit]) -> String {
    let mut lines = vec![format!("[Context — today is {}.]", chrono::Local::now().format("%A %-d %B %Y"))];
    if !hits.is_empty() {
        lines.push("[Excerpts from the user's own documents that may help. Use them when relevant and name the file you relied on. If they do not answer the question, say so rather than guessing.]".into());
        for (i, hit) in hits.iter().enumerate() {
            let name = Path::new(&hit.file).file_name().unwrap_or_default().to_string_lossy();
            lines.push(format!("--- Excerpt {} · {name} ---\n{}", i + 1, hit.text));
        }
        lines.push("--- End of excerpts ---".into());
    }
    format!("{}\n\n{text}", lines.join("\n"))
}

/// A message as the model reads it: its attached documents, then its text.
fn with_documents(message: &Message) -> String {
    if message.files.is_empty() {
        return message.content.clone();
    }
    let mut parts: Vec<String> = Vec::new();
    for file in &message.files {
        let note = if file.truncated { " (only the beginning: the document is longer)" } else { "" };
        parts.push(format!("[Attached document: {}{note}]\n{}\n[End of {}]", file.name, file.text, file.name));
    }
    parts.push(message.content.clone());
    parts.join("\n\n")
}

/// The most recent messages that fit the model's context window.
fn recent_history(messages: &[Message], context_length: u32) -> Vec<Value> {
    let mut budget = context_length as i64 * 5 / 2; // characters; roughly 60% of the window
    let mut kept = Vec::new();
    for message in messages.iter().rev() {
        let content = with_documents(message);
        budget -= content.chars().count() as i64;
        if budget < 0 && !kept.is_empty() {
            break;
        }
        let mut entry = json!({ "role": message.role, "content": content });
        if !message.images.is_empty() {
            entry["images"] = json!(message.images);
        }
        kept.push(entry);
    }
    kept.reverse();
    kept
}

/// Answer the last (user) message of `chat` in the background.
pub fn send(mut chat: Chat, wake: impl Fn() + Send + 'static) -> Handle {
    let live = Arc::new(Mutex::new(Live::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = Handle { live: live.clone(), cancel: cancel.clone() };

    std::thread::spawn(move || {
        let mut reply = Message { role: "assistant".into(), ..Default::default() };
        let outcome = answer(&chat, &mut reply, &live, &cancel, &wake);
        reply.stopped = cancel.load(Ordering::Relaxed);

        let mut state = live.lock().unwrap();
        if let Err(error) = outcome {
            state.error = Some(error);
        }
        // Whatever was produced is kept, including a partial answer.
        if !reply.content.is_empty() || !reply.steps.is_empty() {
            chat.messages.push(reply.clone());
            save(&mut chat);
            state.result = Some(reply);
        }
        state.approval = None;
        state.done = true;
        drop(state);
        wake();
    });
    handle
}

fn answer(chat: &Chat, reply: &mut Message, live: &Arc<Mutex<Live>>, cancel: &Arc<AtomicBool>, wake: &impl Fn()) -> Result<(), String> {
    let settings = store::settings();
    let text = chat.messages.last().map(|m| m.content.clone()).unwrap_or_default();
    let notice = |line: String| {
        live.lock().unwrap().notices.push(line);
        wake();
    };

    let mut hits = Vec::new();
    if settings.use_knowledge {
        match knowledge::search(&text, 6) {
            Ok(found) => hits = found,
            Err(error) => notice(format!("Document search was skipped: {error}")),
        }
    }
    for hit in &hits {
        if !reply.sources.contains(&hit.file) {
            reply.sources.push(hit.file.clone());
        }
    }

    let mut history = recent_history(&chat.messages, settings.context_length);
    if let Some(last) = history.last_mut() {
        // Keep the attached documents in front of the question.
        let asked = chat.messages.last().map(with_documents).unwrap_or(text.clone());
        last["content"] = json!(with_context(&asked, &hits));
    }

    let capabilities = ollama::capabilities(&chat.model);
    let can = |c: &str| capabilities.iter().any(|x| x == c);
    if !can("vision") && history.iter().any(|m| m.get("images").is_some()) {
        notice("This model cannot see images. Pick a model that can (most recommended ones do) in the list above.".into());
        for message in history.iter_mut() {
            if let Some(entry) = message.as_object_mut() {
                entry.remove("images");
            }
        }
    }
    // The tools on offer: OpenProject and the calendar, whichever are connected.
    let mut tools: Vec<Value> = Vec::new();
    if openproject::ready() {
        tools.extend(openproject::tool_definitions().as_array().cloned().unwrap_or_default());
    }
    if calendar_tools::ready() {
        tools.extend(calendar_tools::tool_definitions().as_array().cloned().unwrap_or_default());
    }
    let use_tools = !tools.is_empty() && can("tools");
    if !tools.is_empty() && !can("tools") {
        notice("This model cannot use tools, so the calendar and OpenProject are unavailable in this chat.".into());
    }
    // Small models tend to stop after one event or to only describe what they would do.
    if use_tools && calendar_tools::ready() {
        if let Some(last) = history.last_mut() {
            let asked = last["content"].as_str().unwrap_or("").to_string();
            last["content"] = json!(format!("[You can read and change the user's calendar with the calendar tools. To add several events, call calendar_create_event once for each event — several calls in one reply are fine — using exact dates (YYYY-MM-DD). Do not say an event was added unless the tool confirmed it.]\n{asked}"));
        }
    }

    for _ in 0..MAX_TOOL_ROUNDS {
        let mut body = json!({ "model": chat.model, "messages": history, "options": { "num_ctx": settings.context_length } });
        if can("thinking") {
            body["think"] = json!(settings.thinking);
        }
        if use_tools {
            body["tools"] = json!(tools);
        }

        let mut calls: Vec<Value> = Vec::new();
        let mut round_text = String::new();
        let last = ollama::chat(body, cancel, |chunk| {
            let message = &chunk["message"];
            let mut state = live.lock().unwrap();
            if let Some(thinking) = message["thinking"].as_str() {
                state.thinking.push_str(thinking);
                reply.thinking.push_str(thinking);
            }
            if let Some(content) = message["content"].as_str() {
                state.content.push_str(content);
                reply.content.push_str(content);
                round_text.push_str(content);
            }
            if let Some(tool_calls) = message["tool_calls"].as_array() {
                calls.extend(tool_calls.iter().cloned());
            }
            drop(state);
            wake();
        })?;
        if let Some(speed) = last.as_ref().and_then(ollama::speed_of) {
            reply.speed = Some(speed);
        }
        if calls.is_empty() || cancel.load(Ordering::Relaxed) {
            break;
        }

        history.push(json!({ "role": "assistant", "content": round_text, "tool_calls": calls }));
        for call in &calls {
            let name = call["function"]["name"].as_str().unwrap_or("").to_string();
            let args = call["function"]["arguments"].clone();

            let calendar_tool = name.starts_with("calendar_");
            let needs_approval = openproject::needs_approval(&name) || calendar_tools::needs_approval(&name);
            let approve_rest = live.lock().unwrap().approve_rest;
            let approved = if needs_approval && approve_rest {
                true
            } else if needs_approval {
                let (reply_to, decision) = mpsc::channel();
                live.lock().unwrap().approval = Some(Approval { name: name.clone(), args: args.clone(), reply: reply_to });
                wake();
                wait_for_decision(&decision, cancel)
            } else {
                live.lock().unwrap().running = Some(name.clone());
                wake();
                true
            };

            let result = if approved {
                if calendar_tool { calendar_tools::run_tool(&name, &args) } else { openproject::run_tool(&name, &args) }
            } else {
                Err("The user declined this action. Do not retry it; ask what they would like instead.".to_string())
            };
            let step = Step { name: name.clone(), ok: result.is_ok(), error: result.as_ref().err().cloned().unwrap_or_default(), detail: describe_action(&name, &args, result.as_ref().ok()) };
            reply.steps.push(step.clone());
            {
                let mut state = live.lock().unwrap();
                state.running = None;
                state.approval = None;
                state.steps.push(step);
            }
            wake();
            let content = match result {
                Ok(value) => value.to_string(),
                Err(error) => json!({ "error": error }).to_string(),
            };
            history.push(json!({ "role": "tool", "tool_name": name, "content": content }));
        }
    }
    Ok(())
}

/// What a tool did, in a few words for the user: which event, when, and in
/// which calendar; which work package.
pub fn describe_action(name: &str, args: &Value, result: Option<&Value>) -> String {
    let text = |value: &Value, key: &str| value[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    match name {
        "calendar_create_event" | "calendar_update_event" => {
            let mut parts = Vec::new();
            if let Some(title) = text(args, "title").or_else(|| result.and_then(|r| text(r, "title"))) {
                parts.push(format!("“{title}”"));
            }
            let times = text(args, "start").map(|start| match text(args, "end") {
                Some(end) => format!("{start}–{end}"),
                None => start,
            });
            let when: Vec<String> = [text(args, "date"), times].into_iter().flatten().collect();
            if !when.is_empty() {
                parts.push(when.join(" "));
            } else if let Some(start) = result.and_then(|r| text(r, "start")) {
                parts.push(start);
            }
            if let Some(calendar) = result.and_then(|r| text(r, "calendar")) {
                parts.push(crate::tr!("calendar “{}”", calendar));
            }
            parts.join(" · ")
        }
        "calendar_delete_event" => result.and_then(|r| text(&r["event"], "title")).map(|title| format!("“{title}”")).or_else(|| text(args, "occurrence")).unwrap_or_default(),
        "create_work_package" => text(args, "subject").map(|subject| format!("“{subject}”")).unwrap_or_default(),
        "add_comment" => args["id"].as_i64().map(|id| format!("#{id}")).unwrap_or_default(),
        _ => String::new(),
    }
}

fn wait_for_decision(decision: &mpsc::Receiver<bool>, cancel: &AtomicBool) -> bool {
    loop {
        match decision.recv_timeout(Duration::from_millis(200)) {
            Ok(approved) => return approved,
            Err(mpsc::RecvTimeoutError::Timeout) if !cancel.load(Ordering::Relaxed) => continue,
            Err(_) => return false, // stopped, or the window went away
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, content: &str) -> Message {
        Message { role: role.into(), content: content.into(), ..Default::default() }
    }

    #[test]
    fn history_keeps_the_latest_messages_within_budget() {
        let long = "x".repeat(4000);
        let messages = vec![message("user", &long), message("assistant", &long), message("user", "latest question")];
        // 2048 tokens → 5120 characters: the newest two fit, the oldest does not.
        let kept = recent_history(&messages, 2048);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept.last().unwrap()["content"], "latest question");
    }

    #[test]
    fn history_always_keeps_the_newest_message_even_if_huge() {
        let kept = recent_history(&[message("user", &"x".repeat(100_000))], 2048);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn excerpts_are_attached_with_their_file_names() {
        let hits = vec![knowledge::Hit { file: "/nas/contracts/lease.pdf".into(), text: "Rent is due on the 1st.".into() }];
        let prompt = with_context("When is rent due?", &hits);
        assert!(prompt.contains("lease.pdf"));
        assert!(prompt.contains("Rent is due on the 1st."));
        assert!(prompt.ends_with("When is rent due?"));
    }

    #[test]
    fn attached_documents_are_placed_before_the_question() {
        let mut message = message("user", "What is the total?");
        message.files.push(Attachment { name: "budget.xlsx".into(), text: "Rent\t2350".into(), truncated: true });
        let history = recent_history(&[message], 8192);
        let content = history[0]["content"].as_str().unwrap();
        assert!(content.starts_with("[Attached document: budget.xlsx (only the beginning: the document is longer)]\nRent\t2350\n[End of budget.xlsx]"));
        assert!(content.ends_with("What is the total?"));
    }

    #[test]
    fn documents_are_read_cut_to_size_and_odd_files_refused() {
        let dir = std::env::temp_dir().join(format!("localpilot-doc-test-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "Meeting on Friday.   \nBring the contract.\n").unwrap();
        std::fs::write(dir.join("long.md"), "word ".repeat(10_000)).unwrap();
        std::fs::write(dir.join("empty.txt"), "  \n").unwrap();
        std::fs::write(dir.join("song.mp3"), "not text").unwrap();

        let notes = prepare_document(&dir.join("notes.txt")).unwrap();
        assert_eq!((notes.name.as_str(), notes.text.as_str(), notes.truncated), ("notes.txt", "Meeting on Friday.\nBring the contract.", false));
        let long = prepare_document(&dir.join("long.md")).unwrap();
        assert!(long.truncated && long.text.chars().count() == DOCUMENT_LIMIT);
        assert!(prepare_document(&dir.join("empty.txt")).unwrap_err().contains("no readable text"));
        assert!(prepare_document(&dir.join("song.mp3")).unwrap_err().contains("not a kind of file"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn large_transparent_screenshots_are_shrunk_and_flattened_onto_white() {
        use base64::Engine;
        // 3000 x 1000 screenshot, fully transparent on the left half and opaque red on the right.
        let mut shot = image::RgbaImage::new(3000, 1000);
        for (x, _, pixel) in shot.enumerate_pixels_mut() {
            *pixel = if x < 1500 { image::Rgba([0, 0, 0, 0]) } else { image::Rgba([255, 0, 0, 255]) };
        }
        let encoded = prepare_picture(image::DynamicImage::ImageRgba8(shot)).unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap().to_rgb8();
        assert_eq!((decoded.width(), decoded.height()), (1568, 523)); // longest side 1568, same shape
        let (left, right) = (decoded.get_pixel(200, 260), decoded.get_pixel(1400, 260));
        assert!(left.0.iter().all(|c| *c > 245), "transparent area is {left:?}, not white");
        assert!(right[0] > 230 && right[1] < 30 && right[2] < 30, "opaque area is {right:?}, not red");
    }

    #[test]
    fn actions_are_described_with_the_event_its_time_and_its_calendar() {
        let args = json!({ "title": "G1 - English", "date": "2026-11-17", "start": "14:30", "end": "15:30" });
        let result = json!({ "calendar": "Work", "start": "2026-11-17 14:30" });
        assert_eq!(describe_action("calendar_create_event", &args, Some(&result)), "“G1 - English” · 2026-11-17 14:30–15:30 · calendar “Work”");
        // A refused request still says which event it was about.
        assert_eq!(describe_action("calendar_create_event", &args, None), "“G1 - English” · 2026-11-17 14:30–15:30");
        let deleted = json!({ "deleted": true, "event": { "title": "Dentist" } });
        assert_eq!(describe_action("calendar_delete_event", &json!({ "id": "x" }), Some(&deleted)), "“Dentist”");
        assert_eq!(describe_action("add_comment", &json!({ "id": 42 }), None), "#42");
        assert_eq!(describe_action("calendar_list_events", &json!({}), None), "");
    }

    #[test]
    fn title_is_a_single_trimmed_line() {
        let chat = new_chat("  Draft an email\n to   Karim about Friday  ", "m");
        assert_eq!(chat.title, "Draft an email to Karim about Friday");
        assert_eq!(chat.id.len(), 12);
    }
}
