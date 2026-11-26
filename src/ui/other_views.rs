//! The smaller screens: documents & NAS, connections, and settings.
use super::theme;
use crate::app::{App, Confirm, ConfirmAction};
use crate::{knowledge, mac_calendar, openproject, share, store};
use std::time::Duration;
use eframe::egui::{self, RichText};
use crate::i18n::t;
use crate::tr;

impl App {
    pub fn knowledge_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "documents");
            theme::title(ui, &p, t("Documents & NAS"), t("Point the assistant at folders of documents — on this PC or on a network drive — and it will use them to answer."));

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Add a folder"));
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
                    if ui.button(t("Browse…")).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().set_title(t("Choose a folder of documents")).pick_folder() {
                            self.folder_input = folder.to_string_lossy().to_string();
                        }
                    }
                    add = theme::primary(ui, &p, t("Add and read"), !self.folder_input.trim().is_empty()).clicked();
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
                theme::small(ui, &p, t("For a NAS, connect the shared folder on this PC first (Windows: map a network drive or use a \\\\server\\share path; macOS: Finder → Go → Connect to Server; Linux: mount the share), then add its path here. Reads PDF, Word, Excel, PowerPoint, OpenDocument, text, Markdown, CSV and HTML files. Documents never leave this computer."));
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
                            if theme::danger(ui, &p, t("Remove")).clicked() {
                                self.confirm = Some(Confirm {
                                    question: tr!("Stop using “{}”? Your files are not touched.", source.name),
                                    action: ConfirmAction::RemoveFolder(source.id.clone()),
                                });
                            }
                            if ui.add_enabled(job.is_none(), egui::Button::new(t("Update"))).on_hover_text(t("Read new and changed documents")).clicked() {
                                let ctx = ui.ctx().clone();
                                knowledge::start_indexing(&source.id, move || ctx.request_repaint());
                            }
                            let mut enabled = source.enabled;
                            if ui.checkbox(&mut enabled, t("Use in chat")).changed() {
                                knowledge::set_enabled(&source.id, enabled);
                            }
                        });
                    });
                    if let Some(job) = &job {
                        let reading = job.phase.starts_with("Reading");
                        let fraction = if job.total > 0 { job.done as f32 / job.total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(fraction).desired_height(6.0).fill(p.accent).animate(job.total == 0));
                        let mut line = crate::i18n::t_dyn(&job.phase).into_owned();
                        if reading && job.total > 0 {
                            line.push_str(&tr!(" · {} of {}", job.done, job.total));
                        }
                        if !job.current.is_empty() {
                            line.push_str(&format!(" · {}", job.current));
                        }
                        theme::small(ui, &p, line);
                    } else if let Some(error) = &source.error {
                        ui.label(RichText::new(error).size(13.0).color(p.bad));
                    } else if let Some(when) = &source.indexed_at {
                        theme::small(ui, &p, tr!("{} documents read · updated {}", source.files, when));
                        if !source.skipped.is_empty() {
                            egui::CollapsingHeader::new(RichText::new(tr!("{} files could not be read", source.skipped.len())).size(13.0).color(p.muted)).id_salt(&source.id).show(ui, |ui| {
                                for (file, reason) in source.skipped.iter().take(40) {
                                    theme::small(ui, &p, format!("{file} — {reason}"));
                                }
                            });
                        }
                    } else {
                        theme::small(ui, &p, t("Not read yet"));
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
            self.op_message = Some(result.map(|name| tr!("Connected as {}.", name)));
        }

        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "connections");
            theme::title(ui, &p, t("Connections"), t("Let the assistant work with your other tools, and let other tools use your local AI."));

            theme::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    theme::h2(ui, &p, "OpenProject");
                    if self.settings.openproject_enabled {
                        theme::tag(ui, t("Connected"), p.good, p.good.gamma_multiply(0.16));
                    } else {
                        theme::tag(ui, t("Not connected"), p.muted, p.code);
                    }
                });
                theme::muted(ui, &p, t("In chat, ask things like “what is open in the Website project?” or “create a task to renew the domain”. The assistant can read projects and work packages; before it creates or comments on anything, it shows you exactly what and waits for your approval."));
                theme::field_label(ui, &p, t("OpenProject address"));
                ui.add(egui::TextEdit::singleline(&mut self.op_url).hint_text("https://openproject.example.com").desired_width(f32::INFINITY));
                theme::field_label(ui, &p, t("API token"));
                let saved = !self.settings.openproject_token.is_empty();
                ui.add(egui::TextEdit::singleline(&mut self.op_token).password(true).hint_text(if saved { t("Saved — leave empty to keep it") } else { t("Paste your API token") }).desired_width(f32::INFINITY));
                theme::small(ui, &p, t("In OpenProject: your avatar → My account → Access tokens → API → generate."));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if self.op_test.running() {
                        ui.spinner();
                        ui.label(t("Testing…"));
                    } else if theme::primary(ui, &p, t("Test and connect"), !self.op_url.trim().is_empty()).clicked() {
                        let url = self.op_url.clone();
                        let token = if self.op_token.trim().is_empty() { self.settings.openproject_token.clone() } else { self.op_token.clone() };
                        self.op_message = None;
                        self.op_test.start(ui.ctx(), move || openproject::test(&url, &token));
                    }
                    if self.settings.openproject_enabled && ui.button(t("Disconnect")).clicked() {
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
                theme::small(ui, &p, t("Needs a model that supports tools (the recommended ones do). The token is stored on this PC only."));
            });

            self.calendar_card(ui);
            self.sharing_cards(ui);

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Use your local AI from other apps"));
                theme::muted(ui, &p, t("Any app that accepts an “OpenAI-compatible” server — note-taking apps, editors, automation tools, Nextcloud, Open WebUI — can use the models installed here, including your personas."));
                let mut copied = false;
                theme::field_label(ui, &p, t("Server address (base URL)"));
                copied |= theme::copy_row(ui, &p, &format!("{}/v1", self.settings.ollama_url.trim_end_matches('/')));
                theme::field_label(ui, &p, t("API key"));
                copied |= theme::copy_row(ui, &p, "ollama");
                theme::field_label(ui, &p, t("Model name"));
                let models = self.chat_models();
                if models.is_empty() {
                    theme::small(ui, &p, t("Install a model first."));
                }
                for model in &models {
                    copied |= theme::copy_row(ui, &p, model);
                }
                if copied {
                    self.toast(t("Copied"));
                }
                ui.add_space(4.0);
                theme::small(ui, &p, t("This address works for apps on this PC. For apps on another machine or in Docker (a NAS, a server), start Ollama with the setting OLLAMA_HOST=0.0.0.0 and use this PC's network address instead of 127.0.0.1 — only do this on a network you trust."));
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
                theme::h2(ui, &p, t("Calendar"));
                if calendar_tools::ready() {
                    theme::tag(ui, t("Connected"), p.good, p.good.gamma_multiply(0.16));
                }
            });
            theme::muted(ui, &p, t("Let the assistant read your calendar and add, move or delete events — ask “what do I have on Thursday?” or “move my dentist appointment to Friday at 3”. Before each change it shows you exactly what and waits for your approval."));
            let before = self.settings.clone();

            theme::field_label(ui, &p, t("which calendar"));
            let local = matches!(self.settings.calendar_source.as_str(), "" | "local");
            if ui.radio(local, t("The town hall agenda in MairiePilot (kept on this computer or the organisation's server)")).clicked() {
                self.settings.calendar_source = Source::Local.key().to_string();
            }
            if mac_calendar::available() {
                ui.radio_value(&mut self.settings.calendar_source, Source::Mac.key().to_string(), t("This Mac's calendars (every account set up in the Calendar app)"));
            }
            let mut sign_out = None;
            for provider in [Provider::Microsoft, Provider::Google] {
                if let Some(who) = oauth::identity(provider) {
                    ui.horizontal(|ui| {
                        let name = if provider == Provider::Microsoft { t("Outlook calendar") } else { t("Google Calendar") };
                        ui.radio_value(&mut self.settings.calendar_source, Source::Cloud(provider).key().to_string(), format!("{name} — {}", who.email));
                        if ui.small_button(t("Sign out")).clicked() {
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
                theme::small(ui, &p, t("Use an Outlook or Google calendar:"));
                self.sign_in_buttons(ui, false);
            }

            // The Mac's calendars need the system's permission first.
            if self.settings.calendar_source == Source::Mac.key() && mac_calendar::available() {
                match self.mac_calendar.clone() {
                    None => {
                        ui.spinner();
                    }
                    Some((access, calendars, default)) if access == "granted" => {
                        // Name the default calendar: events going somewhere unexpected is confusing.
                        let default_label = match &default {
                            Some(name) => tr!("The Mac's default calendar (“{}”)", name),
                            None => t("The Mac's default calendar").to_string(),
                        };
                        ui.horizontal(|ui| {
                            theme::small(ui, &p, t("New events go to"));
                            let shown = if self.settings.calendar_name.is_empty() { default_label.clone() } else { self.settings.calendar_name.clone() };
                            egui::ComboBox::from_id_salt("calendar_choice").selected_text(shown).show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.calendar_name, String::new(), default_label.clone());
                                for name in &calendars {
                                    ui.selectable_value(&mut self.settings.calendar_name, name.clone(), name);
                                }
                            });
                        });
                    }
                    Some((access, _, _)) if access == "undetermined" => {
                        if self.mac_calendar_task.running() {
                            ui.spinner();
                        } else if theme::primary(ui, &p, t("Allow access to my calendars"), true).clicked() {
                            self.settings.calendar_enabled = true;
                            self.check_calendar_access(ui.ctx(), true);
                        }
                        theme::small(ui, &p, t("Your Mac will ask you to confirm."));
                    }
                    Some(_) => {
                        ui.label(RichText::new(t("This Mac has refused MairiePilot access to calendars.")).color(p.bad));
                        theme::small(ui, &p, t("To allow it: System Settings → Privacy & Security → Calendars → turn on MairiePilot (full access), then come back here."));
                        if ui.button(t("Check again")).clicked() {
                            self.check_calendar_access(ui.ctx(), false);
                        }
                    }
                }
            }

            if calendar_tools::source().is_some() {
                ui.add_space(4.0);
                ui.checkbox(&mut self.settings.calendar_enabled, t("Let the assistant use my calendar in chat"));
                theme::small(ui, &p, t("Needs a model that supports tools (the recommended ones do)."));
            }
            if self.settings != before {
                self.save_settings();
            }
        });
    }

    /// The organisation: make this computer its server, or sign in to it.
    fn sharing_cards(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if let Some(Ok(peers)) = self.sharing.search.take() {
            self.sharing.peers = peers;
            self.sharing.searched = true;
        }
        if let Some(result) = self.sharing.create.take() {
            match result {
                Ok(()) => {
                    self.org_exists = true;
                    self.sharing.admin_password.clear();
                    match share::start() {
                        Ok(()) => self.settings.share_enabled = true,
                        Err(error) => self.toast(error),
                    }
                    self.save_settings();
                    self.toast(t("Organisation created. Add your people in the Management tab."));
                }
                Err(error) => self.sharing.error = error,
            }
        }
        if let Some(result) = self.sharing.connect.take() {
            match result {
                Ok((url, session, server, account)) => {
                    self.settings.ollama_url = url;
                    self.settings.remote_key = session;
                    self.settings.remote_name = server.clone();
                    self.settings.account_username = account.username.clone();
                    self.settings.account_name = account.display_name.clone();
                    self.settings.account_role = account.role.clone();
                    self.settings.default_model.clear();
                    self.save_settings();
                    share::stop();
                    self.sharing.password.clear();
                    self.sharing.error.clear();
                    self.profile = None;
                    self.plan = None;
                    self.admin = crate::ui::admin_view::AdminUi::new();
                    self.scan_hardware(ui.ctx());
                    self.refresh_runtime(ui.ctx());
                    self.toast(tr!("Signed in as {}. Models now run on {}.", account.display_name, server));
                }
                Err(error) => self.sharing.error = error,
            }
        }

        // ---- this PC is signed in to an organisation
        if self.settings.remote() {
            theme::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    theme::h2(ui, &p, t("Your organisation"));
                    theme::tag(ui, t("Signed in"), p.good, p.good.gamma_multiply(0.16));
                });
                ui.label(tr!("{} ({}) on {}", self.settings.account_name, self.settings.account_username, self.settings.remote_name));
                theme::muted(ui, &p, t("Models run on your organisation's server. Your organisation's administrators can read the conversations you have while signed in. Mail, documents and pictures stay on this PC."));
                if ui.button(t("Sign out")).clicked() {
                    // End the session on the server too, without waiting for it.
                    let (url, session) = (self.settings.ollama_url.clone(), self.settings.remote_key.clone());
                    std::thread::spawn(move || {
                        let _ = ureq::post(&format!("{}/localpilot/logout", url.trim_end_matches('/'))).set("x-localpilot-key", &session).timeout(Duration::from_secs(5)).call();
                    });
                    self.settings.ollama_url = store::LOCAL_OLLAMA.to_string();
                    self.settings.remote_key.clear();
                    self.settings.remote_name.clear();
                    self.settings.account_username.clear();
                    self.settings.account_name.clear();
                    self.settings.account_role.clear();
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

        // ---- this PC as the organisation's server
        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, &p, t("Organisation server"));
                if self.settings.share_enabled && self.org_exists {
                    theme::tag(ui, t("Serving"), p.good, p.good.gamma_multiply(0.16));
                }
            });
            if !self.org_exists {
                theme::muted(ui, &p, t("For a company: make this (powerful) computer the server. It runs the models for everyone and keeps your organisation's accounts and conversations in a database on this computer only. Start by creating the first administrator."));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, t("administrator username"));
                        ui.add(egui::TextEdit::singleline(&mut self.sharing.admin_username).hint_text("it.admin").desired_width(180.0));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, t("full name"));
                        ui.add(egui::TextEdit::singleline(&mut self.sharing.admin_name).desired_width(200.0));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, t("password (8 characters or more)"));
                        ui.add(egui::TextEdit::singleline(&mut self.sharing.admin_password).password(true).desired_width(200.0));
                    });
                });
                ui.add_space(4.0);
                if self.sharing.create.running() {
                    ui.spinner();
                } else if theme::primary(ui, &p, t("Create the organisation"), !self.sharing.admin_username.trim().is_empty() && self.sharing.admin_password.chars().count() >= 8).clicked() {
                    let (username, name, password) = (self.sharing.admin_username.clone(), self.sharing.admin_name.clone(), self.sharing.admin_password.clone());
                    self.sharing.error.clear();
                    self.sharing.create.start(ui.ctx(), move || crate::org::create_user(&username, &name, &password, "admin").map(|_| ()));
                }
                if !self.sharing.error.is_empty() {
                    ui.label(RichText::new(&self.sharing.error).color(p.bad));
                }
                return;
            }

            let mut enabled = self.settings.share_enabled;
            if ui.checkbox(&mut enabled, t("Serve this computer's AI to the organisation's computers")).changed() {
                if enabled {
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
                    theme::small(ui, &p, t("This computer:"));
                    ui.label(share::host_name());
                    theme::small(ui, &p, t("· address"));
                    ui.label(RichText::new(share::local_address().map(|a| format!("{a}:{}", share::PORT)).unwrap_or_else(|| t("not connected to a network").into())).monospace());
                });
                let active = share::users();
                if active.is_empty() {
                    theme::small(ui, &p, t("Nobody is using it right now."));
                } else {
                    theme::small(ui, &p, tr!("In use by: {}", active.iter().map(|(person, computer)| if computer.is_empty() { person.clone() } else { format!("{person} ({computer})") }).collect::<Vec<_>>().join(", ")));
                    ui.ctx().request_repaint_after(Duration::from_secs(5));
                }
                if ui.button(t("Manage accounts")).clicked() {
                    self.view = crate::app::View::Admin;
                }
                ui.add_space(4.0);
                theme::small(ui, &p, t("Several people can work at the same time and each can pick any installed model. Every different model in use takes its own share of memory, so agreeing on one or two keeps answers fast; when memory is full, requests wait their turn."));
                theme::small(ui, &p, t("Keep MairiePilot open on this computer. The first time, your system may ask to allow network connections: accept. Use it on your office network or a VPN — sign-ins and conversations are not encrypted on the way."));
            }
        });

        // ---- signing in from an ordinary PC
        if self.settings.share_enabled && self.org_exists {
            return; // the server uses its own models
        }
        theme::card(ui, &p, |ui| {
            theme::h2(ui, &p, t("Sign in to your organisation"));
            theme::muted(ui, &p, t("Use the models on your organisation's server from this PC, with the account your administrator gave you."));
            ui.horizontal(|ui| {
                if self.sharing.search.running() {
                    ui.spinner();
                    ui.label(t("Looking for the server…"));
                } else if ui.button(if self.sharing.searched { t("Look again") } else { t("Find the server") }).clicked() {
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
                theme::small(ui, &p, t("None found. Type the address shown on the server computer."));
            }
            if self.sharing.searched || !self.sharing.address.is_empty() {
                egui::Grid::new("remote_form").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    theme::small(ui, &p, t("Server address"));
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.address).hint_text("192.168.1.20:11435").desired_width(240.0));
                    ui.end_row();
                    theme::small(ui, &p, t("Username"));
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.username).desired_width(240.0));
                    ui.end_row();
                    theme::small(ui, &p, t("Password"));
                    ui.add(egui::TextEdit::singleline(&mut self.sharing.password).password(true).desired_width(240.0));
                    ui.end_row();
                });
                theme::small(ui, &p, t("Your organisation's administrators can read the conversations you have while signed in."));
                ui.horizontal(|ui| {
                    if self.sharing.connect.running() {
                        ui.spinner();
                        ui.label(t("Signing in…"));
                    } else if theme::primary(ui, &p, t("Sign in"), !self.sharing.address.trim().is_empty() && !self.sharing.username.trim().is_empty() && !self.sharing.password.is_empty()).clicked() {
                        let address = self.sharing.address.trim().to_string();
                        let address = if address.contains(':') { address } else { format!("{address}:{}", share::PORT) };
                        let (url, username, password) = (format!("http://{address}"), self.sharing.username.clone(), self.sharing.password.clone());
                        self.sharing.error.clear();
                        self.sharing.connect.start(ui.ctx(), move || crate::org::sign_in(&url, &username, &password).map(|(session, account, server)| (url, session, server, account)));
                    }
                    if !self.sharing.error.is_empty() {
                        ui.label(RichText::new(&self.sharing.error).color(p.bad));
                    }
                });
            }
        });
    }

    /// Which Microsoft accounts the registration lets in, and how to let
    /// personal accounts in when they are refused.
    fn microsoft_account_check(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if let Some(result) = self.ms_check.take() {
            self.ms_accounts = Some(result);
        }
        if crate::oauth::client(crate::oauth::Provider::Microsoft).is_none() {
            return;
        }
        match &self.ms_accounts {
            None => {
                if !self.ms_check.running() {
                    self.ms_check.start(ui.ctx(), crate::oauth::microsoft_accounts);
                }
                theme::small(ui, &p, t("Checking which Microsoft accounts can sign in…"));
            }
            Some(Err(error)) => theme::small(ui, &p, error.as_str()),
            Some(Ok((personal, work))) => {
                let state = |ok: bool| if ok { t("accepted") } else { t("refused") };
                theme::small(ui, &p, tr!("Personal accounts (Outlook.com, Hotmail): {} · Work and school accounts: {}", state(*personal), state(*work)));
                if !*personal {
                    egui::Frame::none().fill(p.code).rounding(12.0).inner_margin(12.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(t("Personal Microsoft accounts are refused by this registration")).color(p.bad));
                        for step in [
                            t("1. Open entra.microsoft.com → App registrations → MairiePilot → Manifest."),
                            t("2. Set \"requestedAccessTokenVersion\" (or \"accessTokenAcceptedVersion\") to 2 and save."),
                            t("3. Then set \"signInAudience\" to \"AzureADandPersonalMicrosoftAccount\" and save."),
                            t("4. Come back here and press Check again. Nothing changes in the app itself."),
                        ] {
                            theme::small(ui, &p, step);
                        }
                    });
                }
                if ui.small_button(t("Check again")).clicked() {
                    self.ms_accounts = None;
                }
            }
        }
    }

    pub fn settings_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "settings");
            theme::title(ui, &p, t("Settings"), t("Sensible defaults are already set; change these only if you need to."));
            let before = self.settings.clone();

            theme::card(ui, &p, |ui| {
                theme::field_label(ui, &p, t("Name shown in the sidebar"));
                ui.add(egui::TextEdit::singleline(&mut self.settings.organisation_name).hint_text(t("e.g. Mairie de Saint-Aubin")).desired_width(f32::INFINITY));
                theme::field_label(ui, &p, "Language / Langue");
                let current = crate::i18n::Language::from_code(&self.settings.language);
                egui::ComboBox::from_id_salt("language").selected_text(current.name()).show_ui(ui, |ui| {
                    for language in crate::i18n::Language::ALL {
                        if ui.selectable_label(language == current, language.name()).clicked() {
                            self.settings.language = language.code().to_string();
                            crate::i18n::set(language);
                        }
                    }
                });
                theme::field_label(ui, &p, t("Conversation memory (context window)"));
                egui::ComboBox::from_id_salt("context").selected_text(tr!("{}k tokens", self.settings.context_length / 1024)).show_ui(ui, |ui| {
                    for size in [4096u32, 8192, 16384, 32768] {
                        let label = tr!("{}k tokens{}", size / 1024, if size == 8192 { t(" (default)") } else { "" });
                        ui.selectable_value(&mut self.settings.context_length, size, label);
                    }
                });
                theme::small(ui, &p, t("How much text the model keeps in view at once. Larger values handle longer documents but use more memory and slow answers down."));

                theme::field_label(ui, &p, t("Ollama address"));
                ui.add(egui::TextEdit::singleline(&mut self.settings.ollama_url).desired_width(f32::INFINITY));
                theme::small(ui, &p, t("Change this to use models running on another machine, such as a GPU server on your network."));

                theme::field_label(ui, &p, t("Document search model"));
                ui.add(egui::TextEdit::singleline(&mut self.settings.embed_model).desired_width(f32::INFINITY));
                theme::small(ui, &p, t("Small helper model used to find passages in your documents. After changing it, press Update on each folder."));
            });
            if self.settings != before {
                self.save_settings(); // settings are saved as you change them
            }

            let before = self.settings.clone();
            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Sign-in setup"));
                theme::muted(ui, &p, t("“Sign in with Microsoft” and “Sign in with Google” need MairiePilot to be registered once with each of them — by you or your IT department, free of charge. The identifiers below are not passwords."));
                for provider in [crate::oauth::Provider::Microsoft, crate::oauth::Provider::Google] {
                    ui.add_space(6.0);
                    let built_in = crate::oauth::built_in(provider);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(provider.label()).size(16.0));
                        if built_in {
                            theme::tag(ui, t("Ready"), p.good, p.good.gamma_multiply(0.16));
                        }
                    });
                    if built_in {
                        theme::small(ui, &p, t("Built into this version: people only press “Sign in”, nothing to set up."));
                    }
                    if provider == crate::oauth::Provider::Microsoft {
                        self.microsoft_account_check(ui);
                    }
                    let heading = if built_in { t("Use your organisation's own registration instead") } else { t("Set it up") };
                    egui::CollapsingHeader::new(RichText::new(heading).size(13.0).color(p.muted)).id_salt(("signin_setup", provider.label())).default_open(crate::oauth::client(provider).is_none()).show(ui, |ui| {
                        self.sign_in_setup(ui, provider);
                    });
                }
                // Company Microsoft 365 accounts (e.g. a school or employer address) may need IT approval once.
                if let Some(link) = crate::oauth::admin_approval_link() {
                    ui.add_space(8.0);
                    theme::field_label(ui, &p, "for company and school microsoft accounts");
                    theme::small(ui, &p, t("If people see “Need admin approval” when signing in with a work or school address, their IT department has to approve MairiePilot once for everyone. Send them this link (it is safe to share):"));
                    if theme::copy_row(ui, &p, &link) {
                        self.toast("Copied");
                    }
                }
            });
            if self.settings != before {
                self.save_settings();
            }

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Your data"));
                theme::muted(ui, &p, t("Conversations, personas, settings and document indexes are stored in this folder on this PC. Nothing is sent anywhere; the only network traffic is downloading the models and tools you ask for."));
                let dir = crate::store::data_dir();
                ui.horizontal(|ui| {
                    if theme::copy_row(ui, &p, &dir.to_string_lossy()) {
                        self.toast(t("Copied"));
                    }
                    if ui.button(t("Open folder")).clicked() {
                        let _ = open::that(&dir);
                    }
                });
            });
        });
    }
}
