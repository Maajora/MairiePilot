//! The conversation screen.
use super::theme::{self, Palette};
use crate::app::{App, Incoming, View};
use crate::calendar;
use crate::chat::{self, Message, Step};
use eframe::egui::{self, Align, Layout, Margin, RichText};
use egui_commonmark::CommonMarkViewer;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use crate::i18n::t;
use crate::tr;

const SUGGESTIONS: &[&str] = &[
    "Draft a traffic order for the Christmas market",
    "Turn my rough notes into meeting minutes",
    "Answer a resident's request",
    "What is in the agenda this week?",
];
const COLUMN: f32 = 760.0;

impl App {
    pub fn chat_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let models = self.chat_models();

        if models.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.28);
                theme::eyebrow(ui, &p, "mairiepilot");
                ui.label(RichText::new(t("Your AI, on your own PC.")).size(44.0));
                ui.add_space(4.0);
                ui.set_max_width(520.0);
                theme::muted(ui, &p, t("A private AI assistant that runs entirely on this computer. First, let's look at your PC and install the model that suits it best."));
                ui.add_space(10.0);
                if theme::primary(ui, &p, t("Check this PC"), true).clicked() {
                    self.view = View::Pc;
                }
            });
            return;
        }

        self.finish_answer_if_done();
        for file in ui.ctx().input(|i| i.raw.dropped_files.clone()) {
            if let Some(path) = file.path {
                self.attach_file(ui.ctx(), &path);
            }
        }
        // A paste that carried no text: a screenshot, a copied picture or copied files.
        if ui.ctx().input_mut(|i| crate::clipboard::take_paste_request(&mut i.events)) {
            self.paste_from_clipboard(ui.ctx());
        }
        // Pictures and documents finish reading in the background.
        let arrived: Vec<Incoming> = self.incoming.lock().unwrap().drain(..).collect();
        for item in arrived {
            match item {
                Incoming::Picture(Ok(picture)) if self.attachments.len() >= 4 => {
                    let _ = picture;
                    self.toast(t("Four pictures per message at most."));
                }
                Incoming::Picture(Ok(picture)) => self.attachments.push(picture),
                Incoming::Document(Ok(document)) => {
                    if document.truncated {
                        self.toast(tr!("{} is long: the assistant will read only the beginning.", document.name));
                    }
                    self.documents.push(document);
                }
                Incoming::Picture(Err(error)) | Incoming::Document(Err(error)) | Incoming::Notice(error) => self.toast(error),
            }
        }
        self.calendar_window(ui.ctx());

        // ---- top bar: which model answers, and what it may draw on
        egui::TopBottomPanel::top("chat_head").frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 28.0, right: 28.0, top: 16.0, bottom: 10.0 })).show_separator_line(false).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let before = self.settings.clone();
                egui::ComboBox::from_id_salt("chat_model").width(260.0).selected_text(self.model_label(&self.settings.default_model)).show_ui(ui, |ui| {
                    for name in &models {
                        let label = self.model_label(name);
                        ui.selectable_value(&mut self.settings.default_model, name.clone(), label);
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(&mut self.settings.use_knowledge, t("Use my documents")).on_hover_text(t("Search your document folders for relevant passages before answering"));
                ui.checkbox(&mut self.settings.thinking, t("Think longer")).on_hover_text(t("Let the model reason step by step first (slower, better on hard questions)"));
                if self.settings.openproject_enabled {
                    theme::tag(ui, t("OpenProject connected"), p.good, p.good.gamma_multiply(0.16));
                }
                if self.settings.remote() {
                    ui.label(RichText::new(t("organisation account")).monospace().size(11.5).color(p.faint)).on_hover_text(t("You are signed in to your organisation's server. Its administrators can read the conversations you have while signed in."));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let has_messages = self.chat.as_ref().is_some_and(|c| !c.messages.is_empty());
                    if self.calendar.task.running() {
                        theme::small(ui, &p, t("Reading the events…"));
                        ui.spinner();
                    } else if ui.add_enabled(has_messages && self.live.is_none(), egui::Button::new(t("Add to calendar"))).on_hover_text(t("Find the events in this conversation — a photo of a timetable, a message with dates — and put them in your calendar")).clicked() {
                        let (model, messages) = (self.settings.default_model.clone(), self.chat.as_ref().map(|c| c.messages.clone()).unwrap_or_default());
                        self.calendar.task.start(ui.ctx(), move || calendar::extract(&model, &messages));
                    }
                });
                if self.settings != before {
                    self.save_settings();
                }
            });
        });

        // ---- what the chosen model can do
        if let Some(model) = self.runtime.models.iter().find(|m| m.name == self.settings.default_model) {
            let skills = crate::skills::of_installed(&model.name, &model.capabilities);
            egui::TopBottomPanel::top("chat_skills").frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 28.0, right: 28.0, top: 4.0, bottom: 14.0 })).show_inside(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::small(ui, &p, t("This model:"));
                    theme::skills(ui, &p, &skills);
                });
            });
        }

        // ---- composer
        let mut send_now = false;
        egui::TopBottomPanel::bottom("composer").frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 20.0, right: 20.0, top: 8.0, bottom: 16.0 })).show_separator_line(false).show_inside(ui, |ui| {
            let side = ((ui.available_width() - COLUMN) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(side);
                egui::Frame::none().fill(p.surface).stroke(egui::Stroke::new(1.0_f32, p.line)).rounding(24.0).inner_margin(Margin::symmetric(16.0, 8.0)).show(ui, |ui| {
                    ui.set_width((ui.available_width() - side).min(COLUMN) - 32.0);
                    // Attached pictures and documents sit above the line being typed.
                    ui.vertical(|ui| {
                    if !self.attachments.is_empty() {
                        let mut remove = None;
                        ui.horizontal(|ui| {
                            for (i, picture) in self.attachments.iter().enumerate() {
                                if let Some(texture) = thumbnail(ui.ctx(), &mut self.thumbnails, picture) {
                                    let size = texture.size_vec2();
                                    ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(texture.id(), size)).fit_to_exact_size(egui::vec2(56.0 * size.x / size.y, 56.0)).rounding(8.0));
                                }
                                if ui.small_button("×").on_hover_text(t("Remove this picture")).clicked() {
                                    remove = Some(i);
                                }
                            }
                        });
                        if let Some(i) = remove {
                            self.attachments.remove(i);
                        }
                    }
                    if !self.documents.is_empty() {
                        let mut remove = None;
                        ui.horizontal_wrapped(|ui| {
                            for (i, document) in self.documents.iter().enumerate() {
                                document_chip(ui, &p, &document.name);
                                if ui.small_button("×").on_hover_text(t("Remove this document")).clicked() {
                                    remove = Some(i);
                                }
                            }
                        });
                        if let Some(i) = remove {
                            self.documents.remove(i);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button(t("Attach")).on_hover_text(tr!("Add a picture or a document (PDF, Word, Excel, PowerPoint, text) for the assistant to read. You can also drop files onto the window, or paste a screenshot with {}.", crate::clipboard::shortcut())).clicked() {
                            let kinds = ["png", "jpg", "jpeg", "webp", "pdf", "docx", "xlsx", "xlsm", "xls", "pptx", "odt", "ods", "odp", "txt", "md", "csv", "tsv", "json", "rtf", "html", "htm", "log", "xml", "yml", "yaml"];
                            if let Some(files) = rfd::FileDialog::new().set_title(t("Choose pictures or documents")).add_filter(t("Pictures and documents"), &kinds).pick_files() {
                                for file in files {
                                    self.attach_file(ui.ctx(), &file);
                                }
                            }
                        }
                        let input_id = egui::Id::new("composer_input");
                        // Enter sends; Shift+Enter makes a new line. The key
                        // must be claimed before the text box sees it.
                        if ui.memory(|m| m.has_focus(input_id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                            send_now = true;
                        }
                        let generating = self.live.is_some();
                        let button_width = 64.0;
                        let can_send = !self.input.trim().is_empty() || !self.attachments.is_empty() || !self.documents.is_empty();
                        let edit = egui::TextEdit::multiline(&mut self.input)
                            .id(input_id)
                            .hint_text(t("Message your assistant…"))
                            .desired_rows(1)
                            .desired_width(ui.available_width() - button_width - 8.0)
                            .frame(false);
                        let response = ui.add(edit);
                        if self.focus_input {
                            response.request_focus();
                            self.focus_input = false;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                            if generating {
                                if ui.button(t("Stop")).clicked() {
                                    if let Some(live) = &self.live {
                                        live.cancel.store(true, Ordering::Relaxed);
                                    }
                                }
                            } else if theme::primary(ui, &p, t("Send"), can_send).clicked() {
                                send_now = true;
                            }
                        });
                    });
                    });
                });
            });
        });

        // ---- the conversation
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.paper)).show_inside(ui, |ui| {
            let empty = self.chat.as_ref().map_or(true, |c| c.messages.is_empty());
            if empty && self.live.is_none() {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.26);
                    theme::eyebrow(ui, &p, t("local assistant"));
                    ui.label(RichText::new(t("How can I help?")).size(44.0));
                    ui.label(RichText::new(t("Everything stays on this computer.")).size(20.0).color(p.faint));
                    ui.add_space(12.0);
                    for suggestion in SUGGESTIONS {
                        if ui.button(crate::i18n::t(suggestion)).clicked() {
                            self.input = crate::i18n::t(suggestion).to_string();
                            self.focus_input = true;
                        }
                    }
                });
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                let side = ((ui.available_width() - COLUMN) / 2.0).max(0.0) + 20.0;
                egui::Frame::none().inner_margin(Margin { left: side, right: side, top: 18.0, bottom: 10.0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if let Some(chat) = &self.chat {
                        for (i, message) in chat.messages.iter().enumerate() {
                            ui.push_id(i, |ui| show_message(ui, &p, &mut self.markdown, &mut self.thumbnails, message, false));
                            ui.add_space(14.0);
                        }
                    }
                    self.show_live(ui);
                });
            });
        });

        if send_now {
            self.send_message(ui.ctx());
        }
    }

    /// The calendar new events go to, in words.
    fn calendar_destination(&self) -> String {
        use crate::calendar_tools::Source;
        use crate::oauth::Provider;
        match crate::calendar_tools::source() {
            Some(Source::Local) => t("the town hall agenda").to_string(),
            Some(Source::Mac) if !self.settings.calendar_name.is_empty() => format!("“{}”", self.settings.calendar_name),
            Some(Source::Mac) => match self.mac_calendar.as_ref().and_then(|(_, _, default)| default.clone()) {
                Some(name) => tr!("“{}” (your Mac's default calendar)", name),
                None => t("your Mac's default calendar").to_string(),
            },
            Some(Source::Cloud(provider)) => {
                let name = if provider == Provider::Microsoft { "Outlook" } else { "Google Calendar" };
                match crate::oauth::identity(provider) {
                    Some(who) => format!("{name} — {}", who.email),
                    None => name.to_string(),
                }
            }
            None => String::new(),
        }
    }

    /// True when events can go straight into the person's calendar.
    fn calendar_is_direct(&self) -> bool {
        match crate::calendar_tools::source() {
            Some(crate::calendar_tools::Source::Local) => true,
            Some(crate::calendar_tools::Source::Mac) => self.mac_calendar.as_ref().is_some_and(|(access, _, _)| access == "granted"),
            Some(crate::calendar_tools::Source::Cloud(_)) => true,
            None => false,
        }
    }

    /// Attach a picture or a document, whichever the file is.
    fn attach_file(&mut self, ctx: &egui::Context, path: &Path) {
        if !is_picture(path) && self.documents.len() >= 5 {
            self.toast(t("Five documents per message at most."));
            return;
        }
        // Large pictures and PDFs take a moment to read; do it off the interface.
        let (queue, path, ctx) = (self.incoming.clone(), path.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            queue.lock().unwrap().push(read_file(&path));
            ctx.request_repaint();
        });
    }

    /// Paste what the clipboard holds besides text: a screenshot or picture
    /// becomes an attached picture, copied files are attached like dropped ones.
    fn paste_from_clipboard(&mut self, ctx: &egui::Context) {
        let (queue, ctx) = (self.incoming.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut arrived = Vec::new();
            match crate::clipboard::read() {
                Ok(crate::clipboard::Content::Picture(picture)) => arrived.push(Incoming::Picture(chat::prepare_picture(picture))),
                Ok(crate::clipboard::Content::Files(files)) => arrived.extend(files.iter().take(5).map(|file| read_file(file))),
                Ok(crate::clipboard::Content::Nothing) => arrived.push(Incoming::Notice(t("There is no picture or file on the clipboard to paste.").to_string())),
                Err(error) => arrived.push(Incoming::Notice(error)),
            }
            queue.lock().unwrap().extend(arrived);
            ctx.request_repaint();
        });
    }

    /// The events the model found, for the user to check before they go
    /// into the calendar.
    fn calendar_window(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        if let Some(result) = self.calendar.task.take() {
            match result {
                Ok(events) if events.is_empty() => self.toast(t("No events found in this conversation.")),
                Ok(events) => {
                    self.calendar.events = events.into_iter().map(|e| (true, e)).collect();
                    self.calendar.open = true;
                }
                Err(error) => self.toast(error),
            }
        }
        if !self.calendar.open {
            return;
        }
        let mut close = false;
        let mut export: Option<bool> = None; // Some(true) = open in the calendar app, Some(false) = save a file
        egui::Window::new(t("Add to calendar")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).frame(egui::Frame::window(&ctx.style()).inner_margin(20.0)).show(ctx, |ui| {
            theme::muted(ui, &p, t("Check what the model read, correct anything, and untick what you do not want."));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                egui::Grid::new("events").num_columns(7).spacing([8.0, 8.0]).show(ui, |ui| {
                    for heading in ["", t("Title"), t("Date"), t("Start"), t("End"), t("Place"), t("Weekly")] {
                        theme::small(ui, &p, heading);
                    }
                    ui.end_row();
                    for (include, event) in self.calendar.events.iter_mut() {
                        ui.checkbox(include, "");
                        ui.add(egui::TextEdit::singleline(&mut event.title).desired_width(200.0));
                        ui.add(egui::TextEdit::singleline(&mut event.date).desired_width(92.0));
                        ui.add(egui::TextEdit::singleline(&mut event.start).desired_width(50.0));
                        ui.add(egui::TextEdit::singleline(&mut event.end).desired_width(50.0));
                        ui.add(egui::TextEdit::singleline(&mut event.location).desired_width(110.0));
                        ui.checkbox(&mut event.weekly, "");
                        ui.end_row();
                        if let (true, Some(problem)) = (*include, event.problem()) {
                            ui.label("");
                            ui.label(RichText::new(problem).size(12.5).color(p.bad));
                            ui.end_row();
                        }
                    }
                });
            });
            let chosen = self.calendar.events.iter().filter(|(include, _)| *include).count();
            let valid = chosen > 0 && self.calendar.events.iter().all(|(include, event)| !*include || event.problem().is_none());
            ui.add_space(8.0);
            // With calendar access (Mac), events go straight in; otherwise
            // they are handed to the calendar app as a file.
            let direct = self.calendar_is_direct();
            let target = match crate::calendar_tools::source() {
                Some(crate::calendar_tools::Source::Local) => t("the town hall agenda").to_string(),
                Some(crate::calendar_tools::Source::Cloud(provider)) if direct => tr!("my {} calendar", provider.label()),
                Some(crate::calendar_tools::Source::Mac) if direct && !self.settings.calendar_name.is_empty() => format!("“{}”", self.settings.calendar_name),
                _ => t("my calendar").to_string(),
            };
            ui.horizontal(|ui| {
                let hint = if direct { t("Adds them to your calendar now") } else { t("Opens them in this computer's calendar app (Apple Calendar, Outlook…), which asks you to confirm") };
                if theme::primary(ui, &p, &tr!("Add {} to {}", chosen, target), valid).on_hover_text(hint).clicked() {
                    export = Some(true);
                }
                if ui.add_enabled(valid, egui::Button::new(t("Save as a file…"))).on_hover_text(t("For Google Calendar on the web: Settings → Import & export → Import")).clicked() {
                    export = Some(false);
                }
                if ui.button(t("Close")).clicked() {
                    close = true;
                }
            });
            if !direct {
                theme::small(ui, &p, t("For Google Calendar, save the file, then in Google Calendar open Settings → Import & export and choose it."));
            }
        });
        if let Some(open_app) = export {
            let events: Vec<calendar::Event> = self.calendar.events.iter().filter(|(include, _)| *include).map(|(_, e)| e.clone()).collect();
            let direct = self.calendar_is_direct();
            let outcome: Result<String, String> = if open_app && direct {
                // Stop at the first failure and say how far it got.
                let mut added = 0;
                let mut failure = None;
                for event in &events {
                    match crate::calendar_tools::create(event) {
                        Ok(_) => added += 1,
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                match failure {
                    None => Ok(tr!("{} added to your calendar.", added)),
                    Some(error) => Err(tr!("{} of {} added, then: {}", added, events.len(), error)),
                }
            } else if open_app {
                calendar::write_file(&events).and_then(|path| open::that(&path).map_err(|e| tr!("Could not open the calendar app: {}", e))).map(|_| t("Sent to your calendar app — confirm there.").to_string())
            } else {
                match rfd::FileDialog::new().set_title(t("Save calendar file")).set_file_name("events.ics").save_file() {
                    Some(path) => std::fs::write(&path, calendar::to_ics(&events)).map_err(|e| e.to_string()).map(|_| t("Calendar file saved.").to_string()),
                    None => return,
                }
            };
            match outcome {
                Ok(message) => {
                    self.toast(message);
                    close = true;
                }
                Err(error) => self.toast(error),
            }
        }
        if close {
            self.calendar.open = false;
        }
    }

    pub(crate) fn send_message(&mut self, ctx: &egui::Context) {
        let mut text = self.input.trim().to_string();
        if (text.is_empty() && self.attachments.is_empty() && self.documents.is_empty()) || self.live.is_some() {
            return;
        }
        if text.is_empty() {
            text = if self.documents.is_empty() { t("Here is a picture. Tell me what it shows.") } else { t("Read what I attached and summarise it.") }.to_string();
        }
        let model = self.settings.default_model.clone();
        let mut chat = self.chat.take().unwrap_or_else(|| chat::new_chat(&text, &model));
        chat.model = model;
        chat.messages.push(Message { role: "user".into(), content: text, images: std::mem::take(&mut self.attachments), files: std::mem::take(&mut self.documents), ..Default::default() });
        chat::save(&mut chat);
        self.input.clear();
        self.focus_input = true;
        let ctx = ctx.clone();
        self.live = Some(chat::send(chat.clone(), move || ctx.request_repaint()));
        self.chat = Some(chat);
        self.chats = chat::list();
    }

    /// When the engine has finished, move its answer into the conversation.
    fn finish_answer_if_done(&mut self) {
        let Some(live) = &self.live else { return };
        let mut state = live.live.lock().unwrap();
        if !state.done {
            return;
        }
        let result = state.result.take();
        let error = state.error.take();
        drop(state);
        self.live = None;
        // The assistant changed the agenda: show it straight away.
        if result.as_ref().is_some_and(|m| m.steps.iter().any(|s| s.ok && s.name.starts_with("calendar_") && s.name != "calendar_list_events")) {
            self.agenda.reload();
            self.home.reload();
        }
        if let (Some(message), Some(chat)) = (result, self.chat.as_mut()) {
            chat.messages.push(message);
        }
        if let Some(error) = error {
            self.toast(tr!("The assistant could not answer: {}", error));
        }
        self.chats = chat::list();
    }

    /// The answer currently being written.
    fn show_live(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let destination = self.calendar_destination();
        let Some(live) = &self.live else { return };
        let mut state = live.live.lock().unwrap();

        for notice in &state.notices {
            theme::small(ui, &p, notice.as_str());
        }
        let partial = Message { role: "assistant".into(), content: state.content.clone(), thinking: state.thinking.clone(), steps: state.steps.clone(), ..Default::default() };
        show_message(ui, &p, &mut self.markdown, &mut self.thumbnails, &partial, true);
        if let Some(name) = &state.running {
            let step = Step { name: name.clone(), ..Default::default() };
            theme::small(ui, &p, format!("…  {}", crate::i18n::t_dyn(step.label())));
        }

        // A change waits here for the user's decision.
        let mut decision = None;
        let mut approve_rest = false;
        if let Some(approval) = &state.approval {
            egui::Frame::none().fill(p.surface).stroke(egui::Stroke::new(1.0_f32, p.line)).rounding(18.0).inner_margin(18.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let question = match approval.name.as_str() {
                    "create_work_package" => t("Create this work package in OpenProject?"),
                    "add_comment" => t("Post this comment in OpenProject?"),
                    "calendar_create_event" => t("Add this event to your calendar?"),
                    "calendar_update_event" => t("Change this event in your calendar?"),
                    "calendar_delete_event" => t("Delete this event from your calendar?"),
                    _ => t("Allow this action?"),
                };
                ui.label(RichText::new(question).strong());
                let calendar_change = approval.name.starts_with("calendar_");
                egui::Grid::new("approval_args").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                    if let Some(args) = approval.args.as_object() {
                        for (key, value) in args {
                            // Internal identifiers mean nothing to the reader.
                            if calendar_change && key == "id" {
                                continue;
                            }
                            ui.label(RichText::new(field_name(key)).color(p.muted));
                            let text = match value {
                                serde_json::Value::Bool(yes) => if *yes { t("Yes") } else { t("No") }.to_string(),
                                serde_json::Value::String(text) => text.clone(),
                                other => other.to_string(),
                            };
                            ui.add(egui::Label::new(text).wrap());
                            ui.end_row();
                        }
                    }
                    if calendar_change {
                        ui.label(RichText::new(t("Calendar")).color(p.muted));
                        ui.label(&destination);
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    if theme::primary(ui, &p, t("Approve"), true).clicked() {
                        decision = Some(true);
                    }
                    if ui.button(t("Approve all")).on_hover_text(t("Approve this change and the others the assistant makes in this answer, without asking again")).clicked() {
                        approve_rest = true;
                        decision = Some(true);
                    }
                    if ui.button(t("Decline")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        } else if state.content.is_empty() && state.running.is_none() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                theme::small(ui, &p, if state.thinking.is_empty() { t("Working…") } else { t("Reasoning…") });
            });
        }
        if approve_rest {
            state.approve_rest = true;
        }
        if let Some(approved) = decision {
            if let Some(approval) = state.approval.take() {
                let _ = approval.reply.send(approved);
            }
        }
    }
}

fn show_message(ui: &mut egui::Ui, p: &Palette, markdown: &mut egui_commonmark::CommonMarkCache, thumbnails: &mut HashMap<u64, egui::TextureHandle>, message: &Message, streaming: bool) {
    if message.role == "user" {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            egui::Frame::none().fill(p.accent_soft).rounding(egui::Rounding { nw: 18.0, ne: 18.0, sw: 18.0, se: 5.0 }).inner_margin(Margin::symmetric(14.0, 9.0)).show(ui, |ui| {
                ui.set_max_width(ui.available_width() * 0.82);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for picture in &message.images {
                        if let Some(texture) = thumbnail(ui.ctx(), thumbnails, picture) {
                            let size = texture.size_vec2();
                            let height = size.y.min(220.0);
                            ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(texture.id(), size)).fit_to_exact_size(egui::vec2(height * size.x / size.y, height)).rounding(10.0));
                        }
                    }
                    if !message.files.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for file in &message.files {
                                document_chip(ui, p, &file.name);
                            }
                        });
                    }
                    ui.add(egui::Label::new(RichText::new(&message.content).color(p.ink)).wrap());
                });
            });
        });
        return;
    }

    if !message.thinking.is_empty() {
        egui::CollapsingHeader::new(RichText::new(if streaming && message.content.is_empty() { t("Reasoning…") } else { t("Reasoning") }).size(13.0).color(p.muted))
            .id_salt("thinking")
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(message.thinking.trim()).size(13.0).color(p.muted)).wrap());
            });
    }
    for step in &message.steps {
        if step.ok {
            theme::small(ui, p, with_detail(format!("✓  {}", crate::i18n::t_dyn(step.label())), &step.detail));
        } else {
            ui.label(RichText::new(format!("{} — {}", with_detail(format!("✕  {}", crate::i18n::t_dyn(step.label())), &step.detail), crate::i18n::t_dyn(&step.error))).size(13.0).color(p.bad));
        }
    }
    if !message.content.is_empty() {
        CommonMarkViewer::new().show(ui, markdown, &message.content);
    }
    if streaming {
        return;
    }

    let has_meta = !message.sources.is_empty() || message.stopped;
    if has_meta {
        ui.horizontal_wrapped(|ui| {
            if !message.sources.is_empty() {
                theme::small(ui, p, t("From your documents:"));
                for file in &message.sources {
                    let name = Path::new(file).file_name().unwrap_or_default().to_string_lossy().to_string();
                    egui::Frame::none().fill(p.code).rounding(99.0).inner_margin(Margin::symmetric(8.0, 1.0)).show(ui, |ui| {
                        ui.label(RichText::new(name).size(12.0).color(p.muted)).on_hover_text(file);
                    });
                }
            }
            if message.stopped {
                theme::small(ui, p, t("Stopped"));
            }
        });
    }
}

/// A picture as a texture, decoded once and then reused.
fn thumbnail(ctx: &egui::Context, cache: &mut HashMap<u64, egui::TextureHandle>, base64_jpeg: &str) -> Option<egui::TextureHandle> {
    use base64::Engine;
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    base64_jpeg.hash(&mut hasher);
    let key = hasher.finish();
    if let Some(texture) = cache.get(&key) {
        return Some(texture.clone());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(base64_jpeg).ok()?;
    let picture = image::load_from_memory(&bytes).ok()?.thumbnail(640, 640).to_rgba8();
    let size = [picture.width() as usize, picture.height() as usize];
    let texture = ctx.load_texture(format!("picture-{key}"), egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw()), egui::TextureOptions::LINEAR);
    cache.insert(key, texture.clone());
    Some(texture)
}

/// A small label naming an attached document.
fn document_chip(ui: &mut egui::Ui, p: &Palette, name: &str) {
    egui::Frame::none().fill(p.code).rounding(8.0).inner_margin(Margin::symmetric(9.0, 4.0)).show(ui, |ui| {
        ui.label(RichText::new(name).monospace().size(12.0).color(p.ink));
    });
}

fn is_picture(path: &Path) -> bool {
    matches!(path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))
}

/// Read one file for attaching, as a picture or a document.
fn read_file(path: &Path) -> Incoming {
    if is_picture(path) { Incoming::Picture(chat::prepare_image(path)) } else { Incoming::Document(chat::prepare_document(path)) }
}

/// A step's label followed by what it was about, when known.
fn with_detail(label: String, detail: &str) -> String {
    if detail.is_empty() { label } else { format!("{label}: {detail}") }
}

/// The name of a field in an approval card.
fn field_name(key: &str) -> String {
    match key {
        "title" => t("What"),
        "date" => t("Day"),
        "start" => t("Starts"),
        "end" => t("Ends"),
        "location" => t("Where"),
        "notes" => t("Notes"),
        "weekly" => t("Every week"),
        "occurrence" => t("Currently"),
        "project" => t("Project"),
        "subject" => t("Subject"),
        "description" => t("Details"),
        "type" => t("Type"),
        "comment" => t("Comment"),
        "id" => t("Number"),
        other => return other.to_string(),
    }
    .to_string()
}
