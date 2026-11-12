//! The smaller screens: documents & NAS, connections, and settings.
use super::theme;
use crate::app::{App, Confirm, ConfirmAction};
use crate::{knowledge, mac_calendar, openproject, share, store};
use std::time::Duration;
use eframe::egui::{self, RichText};

impl App {
    pub fn knowledge_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "documents");
            theme::title(ui, &p, "Documents & NAS", "Point the assistant at folders of documents — on this PC or on a network drive — and it will use them to answer.");

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, "Add a folder");
                let mut add = false;
                ui.horizontal(|ui| {
                    let hint = if cfg!(windows) {
                        r"\\NAS\Documents  or  Z:\Documents"
                    } else if cfg!(target_os = "macos") {
                        "/Volumes/NAS/Documents"
                    } else {
                        "/mnt/nas/documents"
                    };
                    ui.add(egui::TextEdit::singleline(&mut self.folder_input).hint_text(hint).desired_width(ui.available_width() - 230.0));
                    if ui.button("Browse…").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().set_title("Choose a folder of documents").pick_folder() {
                            self.folder_input = folder.to_string_lossy().to_string();
                        }
                    }
                    add = theme::primary(ui, &p, "Add and read", !self.folder_input.trim().is_empty()).clicked();
                });
                if add {
                    match knowledge::add_source(&self.folder_input) {
                        Ok(source) => {
                            let ctx = ui.ctx().clone();
                            knowledge::start_indexing(&source.id, move || ctx.request_repaint());
                            self.folder_input.clear();
                            self.folder_error.clear();
                        }
                        Err(error) => self.folder_error = error,
                    }
                }
                if !self.folder_error.is_empty() {
                    ui.label(RichText::new(&self.folder_error).color(p.bad));
                }
                theme::small(ui, &p, "For a NAS, connect the shared folder on this PC first (Windows: map a network drive or use a \\\\server\\share path; macOS: Finder → Go → Connect to Server; Linux: mount the share), then add its path here. Reads PDF, Word (.docx), text, Markdown, CSV and HTML files. Documents never leave this computer.");
            });

            let mut busy = false;
            for source in knowledge::sources() {
                let job = knowledge::job(&source.id);
                busy |= job.is_some();
                theme::card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&source.name).strong());
                            ui.label(RichText::new(&source.path).monospace().size(12.5).color(p.muted));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if theme::danger(ui, &p, "Remove").clicked() {
                                self.confirm = Some(Confirm {
                                    question: format!("Stop using “{}”? Your files are not touched.", source.name),
                                    action: ConfirmAction::RemoveFolder(source.id.clone()),
                                });
                            }
                            if ui.add_enabled(job.is_none(), egui::Button::new("Update")).on_hover_text("Read new and changed documents").clicked() {
                                let ctx = ui.ctx().clone();
                                knowledge::start_indexing(&source.id, move || ctx.request_repaint());
                            }
                            let mut enabled = source.enabled;
                            if ui.checkbox(&mut enabled, "Use in chat").changed() {
                                knowledge::set_enabled(&source.id, enabled);
                            }
                        });
                    });
                    if let Some(job) = &job {
                        let reading = job.phase.starts_with("Reading");
                        let fraction = if job.total > 0 { job.done as f32 / job.total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(fraction).desired_height(6.0).fill(p.accent).animate(job.total == 0));
                        let mut line = job.phase.clone();
                        if reading && job.total > 0 {
                            line.push_str(&format!(" · {} of {}", job.done, job.total));
                        }
                        if !job.current.is_empty() {
                            line.push_str(&format!(" · {}", job.current));
                        }
                        theme::small(ui, &p, line);
                    } else if let Some(error) = &source.error {
                        ui.label(RichText::new(error).size(13.0).color(p.bad));
                    } else if let Some(when) = &source.indexed_at {
                        theme::small(ui, &p, format!("{} documents read · updated {when}", source.files));
                        if !source.skipped.is_empty() {
                            egui::CollapsingHeader::new(RichText::new(format!("{} files could not be read", source.skipped.len())).size(13.0).color(p.muted)).id_salt(&source.id).show(ui, |ui| {
                                for (file, reason) in source.skipped.iter().take(40) {
                                    theme::small(ui, &p, format!("{file} — {reason}"));
                                }
                            });
                        }
                    } else {
                        theme::small(ui, &p, "Not read yet");
                    }
                });
            }
            if busy {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
            }
        });
    }

    pub fn connections_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if let Some(result) = self.op_test.take() {
            if result.is_ok() {
                self.settings.openproject_url = self.op_url.trim().to_string();
                if !self.op_token.trim().is_empty() {
                    self.settings.openproject_token = self.op_token.trim().to_string();
                    self.op_token.clear();
                }
                self.settings.openproject_enabled = true;
                self.save_settings();
            }
            self.op_message = Some(result.map(|name| format!("Connected as {name}.")));
        }

        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "connections");
            theme::title(ui, &p, "Connections", "Let the assistant work with your other tools, and let other tools use your local AI.");

            theme::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    theme::h2(ui, &p, "OpenProject");
                    if self.settings.openproject_enabled {
                        theme::tag(ui, "Connected", p.good, p.good.gamma_multiply(0.16));
                    } else {
                        theme::tag(ui, "Not connected", p.muted, p.code);
                    }
                });
                theme::muted(ui, &p, "In chat, ask things like “what is open in the Website project?” or “create a task to renew the domain”. The assistant can read projects and work packages; before it creates or comments on anything, it shows you exactly what and waits for your approval.");
                theme::field_label(ui, &p, "OpenProject address");
                ui.add(egui::TextEdit::singleline(&mut self.op_url).hint_text("https://openproject.example.com").desired_width(f32::INFINITY));
                theme::field_label(ui, &p, "API token");
                let saved = !self.settings.openproject_token.is_empty();
                ui.add(egui::TextEdit::singleline(&mut self.op_token).password(true).hint_text(if saved { "Saved — leave empty to keep it" } else { "Paste your API token" }).desired_width(f32::INFINITY));
                theme::small(ui, &p, "In OpenProject: your avatar → My account → Access tokens → API → generate.");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if self.op_test.running() {
                        ui.spinner();
                        ui.label("Testing…");
                    } else if theme::primary(ui, &p, "Test and connect", !self.op_url.trim().is_empty()).clicked() {
                        let url = self.op_url.clone();
                        let token = if self.op_token.trim().is_empty() { self.settings.openproject_token.clone() } else { self.op_token.clone() };
                        self.op_message = None;
                        self.op_test.start(ui.ctx(), move || openproject::test(&url, &token));
                    }
                    if self.settings.openproject_enabled && ui.button("Disconnect").clicked() {
                        self.settings.openproject_enabled = false;
                        self.save_settings();
                        self.op_message = None;
                    }
                    match &self.op_message {
                        Some(Ok(text)) => {
                            ui.label(RichText::new(text).color(p.good));
                        }
                        Some(Err(text)) => {
                            ui.label(RichText::new(text).color(p.bad));
                        }
                        None => {}
                    }
                });
                theme::small(ui, &p, "Needs a model that supports tools (the recommended ones do). The token is stored on this PC only.");
            });

            self.calendar_card(ui);
            self.sharing_cards(ui);

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, "Use your local AI from other apps");
                theme::muted(ui, &p, "Any app that accepts an “OpenAI-compatible” server — note-taking apps, editors, automation tools, Nextcloud, Open WebUI — can use the models installed here, including your personas.");
                let mut copied = false;
                theme::field_label(ui, &p, "Server address (base URL)");
                copied |= theme::copy_row(ui, &p, &format!("{}/v1", self.settings.ollama_url.trim_end_matches('/')));
                theme::field_label(ui, &p, "API key");
                copied |= theme::copy_row(ui, &p, "ollama");
                theme::field_label(ui, &p, "Model name");
                let models = self.chat_models();
                if models.is_empty() {
                    theme::small(ui, &p, "Install a model first.");
                }
                for model in &models {
                    copied |= theme::copy_row(ui, &p, model);
                }
                if copied {
                    self.toast("Copied");
                }
                ui.add_space(4.0);
                theme::small(ui, &p, "This address works for apps on this PC. For apps on another machine or in Docker (a NAS, a server), start Ollama with the setting OLLAMA_HOST=0.0.0.0 and use this PC's network address instead of 127.0.0.1 — only do this on a network you trust.");
            });
        });
    }

    /// Which calendar the assistant uses, and whether it may.
    fn calendar_card(&mut self, ui: &mut egui::Ui) {
        use crate::calendar_tools::{self, Source};
        use crate::oauth::{self, Provider};
        let p = self.palette;
        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, &p, "Calendar");
                if calendar_tools::ready() {
                    theme::tag(ui, "Connected", p.good, p.good.gamma_multiply(0.16));
                }
            });
            theme::muted(ui, &p, "Let the assistant read your calendar and add, move or delete events — ask “what do I have on Thursday?” or “move my dentist appointment to Friday at 3”. Before each change it shows you exactly what and waits for your approval.");
            let before = self.settings.clone();

            theme::field_label(ui, &p, "which calendar");
            if mac_calendar::available() {
                ui.radio_value(&mut self.settings.calendar_source, Source::Mac.key().to_string(), "This Mac's calendars (every account set up in the Calendar app)");
            }
            let mut sign_out = None;
            for provider in [Provider::Microsoft, Provider::Google] {
                if let Some(who) = oauth::identity(provider) {
                    ui.horizontal(|ui| {
                        let name = if provider == Provider::Microsoft { "Outlook calendar" } else { "Google Calendar" };
                        ui.radio_value(&mut self.settings.calendar_source, Source::Cloud(provider).key().to_string(), format!("{name} — {}", who.email));
                        if ui.small_button("Sign out").clicked() {
                            sign_out = Some(provider);
                        }
                    });
                }
            }
            if let Some(provider) = sign_out {
                oauth::sign_out(provider);
                if self.settings.calendar_source == Source::Cloud(provider).key() {
                    self.settings.calendar_source.clear();
                }
                // The mailbox reached through this sign-in goes with it.
                if self.mail.account.provider == Some(provider) {
                    crate::mail::forget_account();
                    self.mail = crate::ui::mail_view::MailState::new();
                }
            }
            if oauth::identity(Provider::Microsoft).is_none() || oauth::identity(Provider::Google).is_none() {
                theme::small(ui, &p, "Use an Outlook or Google calendar:");
                self.sign_in_buttons(ui, false);
            }

            // The Mac's calendars need the system's permission first.
            if self.settings.calendar_source == Source::Mac.key() && mac_calendar::available() {
                match self.mac_calendar.clone() {
                    None => {
                        ui.spinner();
                    }
                    Some((access, calendars)) if access == "granted" => {
                        ui.horizontal(|ui| {
                            theme::small(ui, &p, "New events go to");
                            let shown = if self.settings.calendar_name.is_empty() { "The Mac's default calendar".to_string() } else { self.settings.calendar_name.clone() };
                            egui::ComboBox::from_id_salt("calendar_choice").selected_text(shown).show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.calendar_name, String::new(), "The Mac's default calendar");
                                for name in &calendars {
                                    ui.selectable_value(&mut self.settings.calendar_name, name.clone(), name);
                                }
                            });
                        });
                    }
                    Some((access, _)) if access == "undetermined" => {
                        if self.mac_calendar_task.running() {
                            ui.spinner();
                        } else if theme::primary(ui, &p, "Allow access to my calendars", true).clicked() {
                            self.settings.calendar_enabled = true;
                            self.check_calendar_access(ui.ctx(), true);
                        }
                        theme::small(ui, &p, "Your Mac will ask you to confirm.");
                    }
                    Some(_) => {
                        ui.label(RichText::new("This Mac has refused LocalPilot access to calendars.").color(p.bad));
                        theme::small(ui, &p, "To allow it: System Settings → Privacy & Security → Calendars → turn on LocalPilot (full access), then come back here.");
                        if ui.button("Check again").clicked() {
                            self.check_calendar_access(ui.ctx(), false);
                        }
                    }
                }
            }

            if calendar_tools::source().is_some() {
                ui.add_space(4.0);
                ui.checkbox(&mut self.settings.calendar_enabled, "Let the assistant use my calendar in chat");
                theme::small(ui, &p, "Needs a model that supports tools (the recommended ones do).");
            }
            if self.settings != before {
                self.save_settings();
            }
        });
    }

    /// Two cards: lend this computer's AI to others, or borrow another's.
    fn sharing_cards(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if let Some(Ok(peers)) = self.sharing.search.take() {
            self.sharing.peers = peers;
            self.sharing.searched = true;
        }
        if let Some(result) = self.sharing.connect.take() {
            match result {
                Ok((url, code, name)) => {
                    self.settings.ollama_url = url;
                    self.settings.remote_key = code;
                    self.settings.remote_name = name.clone();
                    self.settings.default_model.clear();
                    self.save_settings();
                    share::stop();
                    self.sharing.code.clear();
                    self.sharing.error.clear();
                    self.profile = None;
                    self.plan = None;
                    self.scan_hardware(ui.ctx());
                    self.refresh_runtime(ui.ctx());
                    self.toast(format!("Connected. Models now run on {name}."));
                }
                Err(error) => self.sharing.error = error,
            }
        }

        if self.settings.remote() {
            theme::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    theme::h2(ui, &p, "Using another computer's AI");
                    theme::tag(ui, "Connected", p.good, p.good.gamma_multiply(0.16));
                });
                theme::muted(ui, &p, format!("Models run on {}. Everything else — conversations, documents, mail — stays on this PC. That computer must be on, with LocalPilot open.", self.settings.remote_name));
                if ui.button("Go back to this PC's own AI").clicked() {
                    self.settings.ollama_url = store::LOCAL_OLLAMA.to_string();
                    self.settings.remote_key.clear();
                    self.settings.remote_name.clear();
                    self.settings.default_model.clear();
                    self.save_settings();
                    self.profile = None;
                    self.plan = None;
                    self.scan_hardware(ui.ctx());
                    self.refresh_runtime(ui.ctx());
                }
            });
            return;
        }

        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, &p, "Share this computer's AI");
                if self.settings.share_enabled {
                    theme::tag(ui, "Sharing", p.good, p.good.gamma_multiply(0.16));
                }
            });
            theme::muted(ui, &p, "Turn this on for a powerful computer, and the other PCs in the office can use its models from their own LocalPilot. Each person gets their own code.");
            let mut enabled = self.settings.share_enabled;
            if ui.checkbox(&mut enabled, "Let other computers on this network use this computer's AI").changed() {
                if enabled {
                    share::set_people(self.settings.share_people.clone());
                    match share::start() {
                        Ok(()) => self.settings.share_enabled = true,
                        Err(error) => self.toast(error),
                    }
                } else {
                    share::stop();
                    self.settings.share_enabled = false;
                }
                self.save_settings();
            }
            if self.settings.share_enabled {
                ui.horizontal(|ui| {
                    theme::small(ui, &p, "This computer:");
                    ui.label(share::host_name());
                    theme::small(ui, &p, "· address");
                    ui.label(RichText::new(share::local_address().map(|a| format!("{a}:{}", share::PORT)).unwrap_or_else(|| "not connected to a network".into())).monospace());
                });

                // One account per person: their own code, removable on its own.
                theme::field_label(ui, &p, "people who may connect");
                let active = share::users();
                let mut changed = false;
                let mut remove = None;
                if self.settings.share_people.is_empty() {
                    theme::small(ui, &p, "Nobody yet. Add each person below and give them their code.");
                }
                egui::Grid::new("share_people").num_columns(4).spacing([22.0, 8.0]).show(ui, |ui| {
                    for (i, person) in self.settings.share_people.iter_mut().enumerate() {
                        ui.label(&person.name);
                        ui.label(RichText::new(&person.code).monospace().size(16.0));
                        match active.iter().find(|(name, _)| *name == person.name) {
                            Some((_, computer)) if !computer.is_empty() => theme::tag(ui, &format!("active · {computer}"), p.good, p.good.gamma_multiply(0.16)),
                            Some(_) => theme::tag(ui, "active", p.good, p.good.gamma_multiply(0.16)),
                            None => theme::small(ui, &p, "not connected"),
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("New code").on_hover_text("Their current code stops working; give them the new one").clicked() {
                                person.code = share::new_key();
                                changed = true;
                            }
                            if ui.small_button(RichText::new("Remove").color(p.bad)).on_hover_text("They can no longer use this computer's AI").clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.end_row();
                    }
                });
                if let Some(i) = remove {
                    self.settings.share_people.remove(i);
                    changed = true;
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.new_person).hint_text("Name, e.g. Marie").desired_width(200.0));
                    let name = self.sharing.new_person.trim().to_string();
                    let taken = self.settings.share_people.iter().any(|person| person.name.eq_ignore_ascii_case(&name));
                    if ui.add_enabled(!name.is_empty() && !taken, egui::Button::new("Add person")).clicked() {
                        self.settings.share_people.push(store::Person { name, code: share::new_key() });
                        self.sharing.new_person.clear();
                        changed = true;
                    }
                    if taken {
                        theme::small(ui, &p, "That name is already in the list.");
                    }
                });
                if changed {
                    share::set_people(self.settings.share_people.clone());
                    self.save_settings();
                }
                if !active.is_empty() {
                    ui.ctx().request_repaint_after(Duration::from_secs(5));
                }
                ui.add_space(4.0);
                theme::small(ui, &p, "Several people can work at the same time and each can pick any installed model. Every different model in use takes its own share of memory, so agreeing on one or two keeps answers fast; when memory is full, requests wait their turn.");
                theme::small(ui, &p, "Keep LocalPilot open on this computer. The first time, your system may ask to allow network connections: accept. Use this on a network you trust — the connection is protected by the codes but not encrypted.");
            }
        });

        theme::card(ui, &p, |ui| {
            theme::h2(ui, &p, "Use another computer's AI");
            theme::muted(ui, &p, "If this PC is modest, borrow the models of a stronger computer on the same network. You keep working here as usual.");
            ui.horizontal(|ui| {
                if self.sharing.search.running() {
                    ui.spinner();
                    ui.label("Looking for computers…");
                } else if ui.button(if self.sharing.searched { "Look again" } else { "Find computers" }).clicked() {
                    self.sharing.search.start(ui.ctx(), || Ok(share::discover(Duration::from_secs(5))));
                }
            });
            for peer in self.sharing.peers.clone() {
                let chosen = self.sharing.chosen.as_ref() == Some(&peer);
                if ui.selectable_label(chosen, format!("{}   ·   {}", peer.name, peer.address)).clicked() {
                    self.sharing.address = format!("{}:{}", peer.address, peer.port);
                    self.sharing.chosen = Some(peer);
                }
            }
            if self.sharing.searched && self.sharing.peers.is_empty() && !self.sharing.search.running() {
                theme::small(ui, &p, "None found. Check that sharing is turned on there, or type the address shown on that computer.");
            }
            if self.sharing.searched || !self.sharing.address.is_empty() {
                egui::Grid::new("remote_form").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    theme::small(ui, &p, "Address");
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.address).hint_text("192.168.1.20:11435").desired_width(240.0));
                    ui.end_row();
                    theme::small(ui, &p, "Access code");
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.code).hint_text("8 characters").desired_width(240.0));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if self.sharing.connect.running() {
                        ui.spinner();
                        ui.label("Connecting…");
                    } else if theme::primary(ui, &p, "Connect", !self.sharing.address.trim().is_empty() && !self.sharing.code.trim().is_empty()).clicked() {
                        let address = self.sharing.address.trim().to_string();
                        let address = if address.contains(':') { address } else { format!("{address}:{}", share::PORT) };
                        let (url, code) = (format!("http://{address}"), self.sharing.code.trim().to_uppercase());
                        self.sharing.error.clear();
                        self.sharing.connect.start(ui.ctx(), move || share::hello(&url, &code).map(|(name, _)| (url, code, name)));
                    }
                    if !self.sharing.error.is_empty() {
                        ui.label(RichText::new(&self.sharing.error).color(p.bad));
                    }
                });
            }
        });
    }

    pub fn settings_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "settings");
            theme::title(ui, &p, "Settings", "Sensible defaults are already set; change these only if you need to.");
            let before = self.settings.clone();

            theme::card(ui, &p, |ui| {
                theme::field_label(ui, &p, "Conversation memory (context window)");
                egui::ComboBox::from_id_salt("context").selected_text(format!("{}k tokens", self.settings.context_length / 1024)).show_ui(ui, |ui| {
                    for size in [4096u32, 8192, 16384, 32768] {
                        let label = format!("{}k tokens{}", size / 1024, if size == 8192 { " (default)" } else { "" });
                        ui.selectable_value(&mut self.settings.context_length, size, label);
                    }
                });
                theme::small(ui, &p, "How much text the model keeps in view at once. Larger values handle longer documents but use more memory and slow answers down.");

                theme::field_label(ui, &p, "Ollama address");
                ui.add(egui::TextEdit::singleline(&mut self.settings.ollama_url).desired_width(f32::INFINITY));
                theme::small(ui, &p, "Change this to use models running on another machine, such as a GPU server on your network.");

                theme::field_label(ui, &p, "Document search model");
                ui.add(egui::TextEdit::singleline(&mut self.settings.embed_model).desired_width(f32::INFINITY));
                theme::small(ui, &p, "Small helper model used to find passages in your documents. After changing it, press Update on each folder.");
            });
            if self.settings != before {
                self.save_settings(); // settings are saved as you change them
            }

            let before = self.settings.clone();
            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, "Sign-in setup");
                theme::muted(ui, &p, "“Sign in with Microsoft” and “Sign in with Google” need LocalPilot to be registered once with each of them — by you or your IT department, free of charge. The identifiers below are not passwords.");
                theme::field_label(ui, &p, "Microsoft application (client) id");
                ui.add(egui::TextEdit::singleline(&mut self.settings.microsoft_client_id).hint_text("00000000-0000-0000-0000-000000000000").desired_width(f32::INFINITY));
                egui::CollapsingHeader::new(RichText::new("How to get it").size(13.0).color(p.muted)).id_salt("ms_steps").show(ui, |ui| {
                    for step in [
                        "1. Open entra.microsoft.com → Applications → App registrations → New registration.",
                        "2. Name: LocalPilot. Supported account types: “Accounts in any organizational directory and personal Microsoft accounts”.",
                        "3. Redirect URI: choose “Public client/native (mobile & desktop)” and enter  http://localhost",
                        "4. Register, then copy the “Application (client) ID” shown on the overview page into the field above.",
                        "5. Under API permissions, add Microsoft Graph → Delegated: Mail.Read, Mail.Send, Calendars.ReadWrite, offline_access, User.Read.",
                    ] {
                        theme::small(ui, &p, step);
                    }
                });
                theme::field_label(ui, &p, "Google client id");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google_client_id).hint_text("….apps.googleusercontent.com").desired_width(f32::INFINITY));
                theme::field_label(ui, &p, "Google client secret");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google_client_secret).password(true).desired_width(f32::INFINITY));
                egui::CollapsingHeader::new(RichText::new("How to get them").size(13.0).color(p.muted)).id_salt("google_steps").show(ui, |ui| {
                    for step in [
                        "1. Open console.cloud.google.com, create a project, and enable the Gmail API and the Google Calendar API.",
                        "2. Under “OAuth consent screen”, choose External, fill in the app name, and add the people who will use it as test users.",
                        "3. Under Credentials → Create credentials → OAuth client ID, choose application type “Desktop app”.",
                        "4. Copy the client ID and the client secret into the fields above.",
                    ] {
                        theme::small(ui, &p, step);
                    }
                });
            });
            if self.settings != before {
                self.save_settings();
            }

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, "Your data");
                theme::muted(ui, &p, "Conversations, personas, settings and document indexes are stored in this folder on this PC. Nothing is sent anywhere; the only network traffic is downloading the models and tools you ask for.");
                let dir = crate::store::data_dir();
                ui.horizontal(|ui| {
                    if theme::copy_row(ui, &p, &dir.to_string_lossy()) {
                        self.toast("Copied");
                    }
                    if ui.button("Open folder").clicked() {
                        let _ = open::that(&dir);
                    }
                });
            });
        });
    }
}
