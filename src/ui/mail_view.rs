//! The mail screen: summaries of the inbox, and replies written from a short
//! instruction that the user reviews before anything is sent.
use super::theme;
use crate::app::{App, Slot};
use crate::mail::{self, Account, Mail};
use eframe::egui::{self, Margin, RichText};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::i18n::t;
use crate::tr;

const QUICK_REPLIES: &[&str] = &["Accept and confirm", "Decline politely", "Ask for more details", "Say I will reply properly later"];
const CHECK_EVERY: Duration = Duration::from_secs(300);
const INBOX_SIZE: u32 = 30;

pub struct MailState {
    pub account: Account,
    /// The account as being edited in the setup form.
    form: Account,
    password: String,
    setup_open: bool,
    setup_error: String,
    test: Slot<Account>,

    mails: Vec<Mail>,
    selected: Option<u32>,
    check: Slot<Vec<Mail>>,
    last_check: Option<Instant>,
    error: String,
    /// Summaries arriving from the background reader: (uid, summary, needs reply).
    summaries: Arc<Mutex<Vec<(u32, String, bool)>>>,
    reading: Arc<AtomicBool>,

    instruction: String,
    draft: String,
    draft_task: Slot<String>,
    send_task: Slot<u32>,
    show_original: bool,
}

impl MailState {
    pub fn new() -> Self {
        let account = mail::account();
        Self {
            // An empty form still shows the usual ports.
            form: if account.configured() { account.clone() } else { mail::guess_servers("") },
            setup_open: !account.configured(),
            account,
            password: String::new(),
            setup_error: String::new(),
            test: Slot::new(),
            mails: mail::inbox(),
            selected: None,
            check: Slot::new(),
            last_check: None,
            error: String::new(),
            summaries: Default::default(),
            reading: Default::default(),
            instruction: String::new(),
            draft: String::new(),
            draft_task: Slot::new(),
            send_task: Slot::new(),
            show_original: false,
        }
    }

    fn select(&mut self, uid: u32) {
        if self.selected != Some(uid) {
            self.selected = Some(uid);
            self.instruction.clear();
            self.draft.clear();
            self.show_original = false;
        }
    }
}

impl App {
    pub fn mail_view(&mut self, ui: &mut egui::Ui) {
        self.mail_housekeeping(ui.ctx());
        if self.mail.setup_open {
            self.mail_setup(ui);
            return;
        }
        let p = self.palette;

        egui::SidePanel::left("mail_list").exact_width(360.0).resizable(false).frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 20.0, right: 8.0, top: 22.0, bottom: 0.0 })).show_inside(ui, |ui| {
            theme::eyebrow(ui, &p, "inbox");
            ui.horizontal(|ui| {
                ui.label(RichText::new(t("Mail")).size(28.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(t("Account")).clicked() {
                        self.mail.form = self.mail.account.clone();
                        self.mail.setup_open = true;
                    }
                    if self.mail.check.running() {
                        ui.spinner();
                    } else if ui.small_button(t("Check now")).clicked() {
                        self.check_mail(ui.ctx());
                    }
                });
            });
            theme::small(ui, &p, self.mail.account.email.as_str());
            if !self.mail.error.is_empty() {
                ui.label(RichText::new(&self.mail.error).size(13.0).color(p.bad));
            }
            if self.mail.reading.load(Ordering::Relaxed) {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    theme::small(ui, &p, t("Reading new messages…"));
                });
            }
            ui.add_space(6.0);

            let mut clicked = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if self.mail.mails.is_empty() {
                    theme::muted(ui, &p, if self.mail.check.running() { t("Fetching your messages…") } else { t("No messages yet.") });
                }
                for item in &self.mail.mails {
                    let selected = self.mail.selected == Some(item.uid);
                    let frame = egui::Frame::none().fill(if selected { p.surface } else { p.paper }).rounding(14.0).inner_margin(Margin::symmetric(14.0, 10.0));
                    let response = frame
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(clip(item.sender(), 26)).color(p.ink));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if item.replied {
                                        theme::tag(ui, "replied", p.good, p.good.gamma_multiply(0.16));
                                    } else if item.needs_reply {
                                        theme::tag(ui, t("to answer"), p.accent_ink, p.accent);
                                    }
                                });
                            });
                            ui.label(RichText::new(clip(&item.subject, 44)).size(13.5).color(p.muted));
                            let summary = if item.summary.is_empty() { "…".to_string() } else { clip(&item.summary, 120) };
                            ui.add(egui::Label::new(RichText::new(summary).size(13.0).color(p.faint)).wrap());
                        })
                        .response;
                    if response.interact(egui::Sense::click()).clicked() {
                        clicked = Some(item.uid);
                    }
                }
            });
            if let Some(uid) = clicked {
                self.mail.select(uid);
            }
        });

        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.paper)).show_inside(ui, |ui| {
            let Some(current) = self.mail.selected.and_then(|uid| self.mail.mails.iter().find(|m| m.uid == uid)).cloned() else {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.36);
                    theme::muted(ui, &p, t("Choose a message to see its summary and answer it."));
                });
                return;
            };
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::none().inner_margin(Margin { left: 22.0, right: 28.0, top: 24.0, bottom: 40.0 }).show(ui, |ui| {
                    ui.set_max_width(760.0);
                    self.mail_detail(ui, &current);
                });
            });
        });
    }

    fn mail_detail(&mut self, ui: &mut egui::Ui, current: &Mail) {
        let p = self.palette;
        theme::eyebrow(ui, &p, &format!("{} · {}", current.from_email, current.date));
        ui.label(RichText::new(&current.subject).size(26.0));
        ui.add_space(8.0);

        theme::card(ui, &p, |ui| {
            theme::field_label(ui, &p, "summary");
            if current.summary.is_empty() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    theme::muted(ui, &p, t("The model is reading this message…"));
                });
            } else {
                ui.add(egui::Label::new(RichText::new(&current.summary).size(16.0)).wrap());
            }
            ui.add_space(4.0);
            if ui.link(RichText::new(if self.mail.show_original { t("Hide the original message") } else { t("Show the original message") }).size(13.0)).clicked() {
                self.mail.show_original = !self.mail.show_original;
            }
            if self.mail.show_original {
                egui::Frame::none().fill(p.code).rounding(12.0).inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(&current.body).size(13.5).color(p.muted)).wrap());
                });
            }
        });

        theme::card(ui, &p, |ui| {
            if self.mail.draft.is_empty() {
                theme::field_label(ui, &p, t("what should the answer say?"));
                ui.add(egui::TextEdit::multiline(&mut self.mail.instruction).hint_text(t("e.g. yes for Thursday, but after 2 pm — ask him to send the agenda")).desired_rows(2).desired_width(f32::INFINITY));
                ui.horizontal_wrapped(|ui| {
                    for quick in QUICK_REPLIES {
                        if ui.small_button(*quick).clicked() {
                            self.mail.instruction = quick.to_string();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if self.mail.draft_task.running() {
                        ui.spinner();
                        ui.label(t("Writing the reply…"));
                    } else if theme::primary(ui, &p, t("Write the reply"), !self.mail.instruction.trim().is_empty()).clicked() {
                        self.write_reply(ui.ctx(), current);
                    }
                    theme::small(ui, &p, t("Nothing is sent until you have read it and pressed Send."));
                });
            } else {
                // The one moment the app asks for attention: the finished draft.
                theme::field_label(ui, &p, t("draft — check it before sending"));
                ui.label(RichText::new(format!("To: {} <{}>", current.from_name, current.from_email)).size(13.5).color(p.muted));
                ui.label(RichText::new(tr!("Subject: {}", mail::reply_subject(&current.subject))).size(13.5).color(p.muted));
                ui.add(egui::TextEdit::multiline(&mut self.mail.draft).desired_rows(9).desired_width(f32::INFINITY));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if self.mail.send_task.running() {
                        ui.spinner();
                        ui.label(t("Sending…"));
                    } else {
                        if theme::primary(ui, &p, t("Send"), !self.mail.draft.trim().is_empty()).clicked() {
                            let (account, message, body) = (self.mail.account.clone(), current.clone(), self.mail.draft.clone());
                            self.mail.send_task.start(ui.ctx(), move || {
                                mail::send(&account, &message, &body)?;
                                Ok(message.uid)
                            });
                        }
                        if self.mail.draft_task.running() {
                            ui.spinner();
                        } else if ui.button(t("Rewrite")).on_hover_text(t("Write it again from the same instruction")).clicked() {
                            self.write_reply(ui.ctx(), current);
                        }
                        if ui.button(t("Discard")).clicked() {
                            self.mail.draft.clear();
                        }
                    }
                });
            }
        });
    }

    fn write_reply(&mut self, ctx: &egui::Context, current: &Mail) {
        let model = self.settings.default_model.clone();
        if model.is_empty() {
            self.toast(t("Install a model first, on the “This PC & models” page."));
            return;
        }
        let (account, message, instruction) = (self.mail.account.clone(), current.clone(), self.mail.instruction.clone());
        self.mail.draft_task.start(ctx, move || mail::draft_reply(&model, &account, &message, &instruction));
    }

    fn check_mail(&mut self, ctx: &egui::Context) {
        self.mail.last_check = Some(Instant::now());
        let account = self.mail.account.clone();
        self.mail.check.start(ctx, move || mail::fetch(&account, INBOX_SIZE));
    }

    /// Have the model read messages that have no summary yet, newest first.
    fn read_new_mail(&mut self, ctx: &egui::Context) {
        let model = self.settings.default_model.clone();
        let unread: Vec<Mail> = self.mail.mails.iter().filter(|m| m.summary.is_empty()).cloned().collect();
        if model.is_empty() || unread.is_empty() || self.mail.reading.swap(true, Ordering::Relaxed) {
            return;
        }
        let (results, reading, ctx) = (self.mail.summaries.clone(), self.mail.reading.clone(), ctx.clone());
        std::thread::spawn(move || {
            for message in unread {
                let (summary, needs_reply) = mail::summarise(&model, &message).unwrap_or_else(|error| (tr!("(Could not summarise: {})", error), false));
                results.lock().unwrap().push((message.uid, summary, needs_reply));
                ctx.request_repaint();
            }
            reading.store(false, Ordering::Relaxed);
            ctx.request_repaint();
        });
    }

    fn mail_housekeeping(&mut self, ctx: &egui::Context) {
        if !self.mail.account.configured() {
            return;
        }
        if let Some(result) = self.mail.check.take() {
            match result {
                Ok(mails) => {
                    self.mail.error.clear();
                    self.mail.mails = mails;
                    self.read_new_mail(ctx);
                }
                Err(error) => self.mail.error = error,
            }
        }
        let arrived: Vec<(u32, String, bool)> = self.mail.summaries.lock().unwrap().drain(..).collect();
        if !arrived.is_empty() {
            for (uid, summary, needs_reply) in arrived {
                if let Some(item) = self.mail.mails.iter_mut().find(|m| m.uid == uid) {
                    item.summary = summary;
                    item.needs_reply = needs_reply;
                }
            }
            mail::save_inbox(&self.mail.mails);
        }
        if let Some(result) = self.mail.draft_task.take() {
            match result {
                Ok(draft) => self.mail.draft = draft,
                Err(error) => self.toast(error),
            }
        }
        if let Some(result) = self.mail.send_task.take() {
            match result {
                Ok(uid) => {
                    let mut to = String::new();
                    if let Some(item) = self.mail.mails.iter_mut().find(|m| m.uid == uid) {
                        item.replied = true;
                        to = item.sender().to_string();
                    }
                    mail::save_inbox(&self.mail.mails);
                    self.mail.draft.clear();
                    self.mail.instruction.clear();
                    self.toast(tr!("Sent to {}.", to));
                }
                Err(error) => self.toast(error),
            }
        }
        // Check on opening the screen, then every few minutes while it is open.
        let due = self.mail.last_check.map_or(true, |at| at.elapsed() > CHECK_EVERY);
        if due && !self.mail.check.running() && !self.mail.setup_open {
            self.check_mail(ctx);
        }
        ctx.request_repaint_after(Duration::from_secs(20));
    }

    fn mail_setup(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if let Some(result) = self.mail.test.take() {
            match result {
                Ok(account) => {
                    self.mail.account = account;
                    self.mail.password.clear();
                    self.mail.setup_error.clear();
                    self.mail.setup_open = false;
                    self.mail.last_check = None;
                }
                Err(error) => self.mail.setup_error = error,
            }
        }
        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "mail");
            theme::title(ui, &p, t("Connect your mailbox"), t("The assistant summarises what arrives and writes replies from a few words. You read every reply before it goes out."));

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Sign in"));
                theme::muted(ui, &p, t("For Outlook, Microsoft 365 and Gmail: sign in in your browser. MairiePilot never sees your password, and the same sign-in gives the assistant your calendar."));
                self.sign_in_buttons(ui, true);
            });

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Or use an address and password"));
                let form = &mut self.mail.form;
                theme::field_label(ui, &p, t("email address"));
                let before = form.email.clone();
                ui.add(egui::TextEdit::singleline(&mut form.email).hint_text("you@company.com").desired_width(f32::INFINITY));
                if form.email != before {
                    // Fill in the server settings for this address as it is typed.
                    let guess = mail::guess_servers(&form.email);
                    (form.imap_host, form.imap_port, form.smtp_host, form.smtp_port) = (guess.imap_host, guess.imap_port, guess.smtp_host, guess.smtp_port);
                }
                theme::field_label(ui, &p, "password");
                let saved = self.mail.account.configured() && self.mail.account.provider.is_none() && self.mail.account.email == form.email;
                ui.add(egui::TextEdit::singleline(&mut self.mail.password).password(true).hint_text(if saved { t("Saved — leave empty to keep it") } else { t("Mailbox password, or an app password") }).desired_width(f32::INFINITY));
                theme::small(ui, &p, t("Gmail, iCloud and Yahoo require an “app password” (created in the account's security settings) instead of your normal password. For Microsoft 365 and Outlook.com, use “Sign in with Microsoft” above. The password is kept in this computer's keychain."));
                theme::field_label(ui, &p, t("your name, as recipients should see it"));
                ui.add(egui::TextEdit::singleline(&mut form.name).hint_text(t("First name Last name")).desired_width(f32::INFINITY));

                ui.add_space(4.0);
                egui::CollapsingHeader::new(RichText::new(t("Server settings")).size(13.0).color(p.muted)).id_salt("mail_servers").show(ui, |ui| {
                    egui::Grid::new("servers").num_columns(4).spacing([10.0, 8.0]).show(ui, |ui| {
                        theme::small(ui, &p, t("Incoming (IMAP)"));
                        ui.add_sized([280.0, 26.0], egui::TextEdit::singleline(&mut form.imap_host).hint_text("imap.example.com"));
                        theme::small(ui, &p, "port");
                        ui.add(egui::DragValue::new(&mut form.imap_port));
                        ui.end_row();
                        theme::small(ui, &p, t("Outgoing (SMTP)"));
                        ui.add_sized([280.0, 26.0], egui::TextEdit::singleline(&mut form.smtp_host).hint_text("smtp.example.com"));
                        theme::small(ui, &p, "port");
                        ui.add(egui::DragValue::new(&mut form.smtp_port));
                        ui.end_row();
                    });
                });

                if !self.mail.setup_error.is_empty() {
                    ui.label(RichText::new(&self.mail.setup_error).color(p.bad));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if self.mail.test.running() {
                        ui.spinner();
                        ui.label(t("Connecting…"));
                    } else if theme::primary(ui, &p, t("Connect"), self.mail.form.configured() && (saved || !self.mail.password.is_empty())).clicked() {
                        let (mut account, typed) = (self.mail.form.clone(), self.mail.password.clone());
                        account.provider = None;
                        self.mail.test.start(ui.ctx(), move || {
                            let password = if typed.is_empty() { mail::password(&account)? } else { typed.clone() };
                            mail::test(&account, &password)?;
                            mail::save_account(&account, &typed)?;
                            Ok(account)
                        });
                    }
                    if self.mail.account.configured() {
                        if ui.button(t("Cancel")).clicked() {
                            self.mail.setup_open = false;
                        }
                        if theme::danger(ui, &p, t("Disconnect this mailbox")).clicked() {
                            mail::forget_account();
                            self.mail = MailState::new();
                        }
                    }
                });
            });
            theme::small(ui, &p, t("Your mail is read on this computer by the local model. Messages are opened read-only: nothing is marked as read, moved or deleted. With a shared AI computer, message text travels to that computer over your network."));
        });
    }
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max { flat } else { format!("{}…", flat.chars().take(max).collect::<String>().trim_end()) }
}
