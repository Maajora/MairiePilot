//! "Management": the administrators' view of the organisation — accounts,
//! their activity, and the conversations of each account.
use super::theme;
use crate::app::{App, Confirm, ConfirmAction, Slot};
use crate::chat::Chat;
use crate::org::{self, ChatSummary, User, UserChange};
use eframe::egui::{self, RichText};
use crate::i18n::t;
use crate::tr;

pub struct AdminUi {
    /// On the server itself, an administrator's password opens this screen.
    unlocked: bool,
    unlock_username: String,
    unlock_password: String,
    unlock: Slot<User>,
    error: String,

    users: Vec<User>,
    loaded: bool,
    users_task: Slot<Vec<User>>,
    filter: String,
    /// Result of a change (create, reset, disable, delete): a message to show.
    pub action: Slot<String>,

    new_username: String,
    new_name: String,
    new_password: String,
    new_is_admin: bool,
    /// The account whose password is being replaced, and the new one.
    reset: Option<(i64, String)>,

    /// The account whose conversations are being looked at.
    viewing: Option<User>,
    chats: Vec<ChatSummary>,
    chats_task: Slot<Vec<ChatSummary>>,
    chat: Option<Chat>,
    chat_task: Slot<Chat>,
}

impl AdminUi {
    pub fn new() -> Self {
        Self {
            unlocked: false,
            unlock_username: String::new(),
            unlock_password: String::new(),
            unlock: Slot::new(),
            error: String::new(),
            users: Vec::new(),
            loaded: false,
            users_task: Slot::new(),
            filter: String::new(),
            action: Slot::new(),
            new_username: String::new(),
            new_name: String::new(),
            new_password: org::suggest_password(),
            new_is_admin: false,
            reset: None,
            viewing: None,
            chats: Vec::new(),
            chats_task: Slot::new(),
            chat: None,
            chat_task: Slot::new(),
        }
    }
}

impl App {
    /// True when this person may open the Management screen.
    pub fn can_manage(&self) -> bool {
        (org::is_server() && self.org_exists) || (self.settings.remote() && self.settings.account_role == "admin")
    }

    pub fn admin_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        self.admin_housekeeping(ui.ctx());

        // The server's own keyboard is not proof of being an administrator.
        if org::is_server() && !self.admin.unlocked {
            theme::page(ui, |ui| {
                theme::eyebrow(ui, &p, "management");
                theme::title(ui, &p, t("Management"), t("Enter an administrator's username and password to manage the organisation."));
                theme::card(ui, &p, |ui| {
                    theme::field_label(ui, &p, t("administrator username"));
                    ui.add(egui::TextEdit::singleline(&mut self.admin.unlock_username).desired_width(320.0));
                    theme::field_label(ui, &p, "password");
                    ui.add(egui::TextEdit::singleline(&mut self.admin.unlock_password).password(true).desired_width(320.0));
                    if !self.admin.error.is_empty() {
                        ui.label(RichText::new(&self.admin.error).color(p.bad));
                    }
                    ui.add_space(4.0);
                    if self.admin.unlock.running() {
                        ui.spinner();
                    } else if theme::primary(ui, &p, t("Open"), !self.admin.unlock_username.trim().is_empty() && !self.admin.unlock_password.is_empty()).clicked() {
                        let (username, password) = (self.admin.unlock_username.clone(), std::mem::take(&mut self.admin.unlock_password));
                        self.admin.unlock.start(ui.ctx(), move || {
                            let (token, user) = org::login(&username, &password)?;
                            org::logout(&token); // only the check was needed
                            if user.is_admin() { Ok(user) } else { Err(t("This account is not an administrator.").into()) }
                        });
                    }
                });
            });
            return;
        }

        if let Some(user) = self.admin.viewing.clone() {
            self.admin_conversations(ui, &user);
            return;
        }

        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "management");
            let active = self.admin.users.iter().filter(|u| !u.disabled).count();
            theme::title(ui, &p, t("Management"), &tr!("{} accounts, {} active. Accounts and conversations are kept in your organisation's own database, on its server computer.", self.admin.users.len(), active));
            if !self.admin.error.is_empty() {
                ui.label(RichText::new(&self.admin.error).color(p.bad));
            }

            theme::card(ui, &p, |ui| {
                theme::h2(ui, &p, t("Add an account"));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, "username");
                        ui.add(egui::TextEdit::singleline(&mut self.admin.new_username).hint_text("marie.curie").desired_width(180.0));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, t("full name"));
                        ui.add(egui::TextEdit::singleline(&mut self.admin.new_name).hint_text(t("Marie Curie")).desired_width(200.0));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, &p, t("first password"));
                        ui.add(egui::TextEdit::singleline(&mut self.admin.new_password).font(egui::TextStyle::Monospace).desired_width(160.0));
                    });
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.admin.new_is_admin, t("Administrator")).on_hover_text(t("Can manage accounts and read the organisation's conversations"));
                    let ready = !self.admin.new_username.trim().is_empty() && self.admin.new_password.chars().count() >= 8;
                    if self.admin.action.running() {
                        ui.spinner();
                    } else if theme::primary(ui, &p, t("Create account"), ready).clicked() {
                        let (username, name, password, role) = (self.admin.new_username.clone(), self.admin.new_name.clone(), self.admin.new_password.clone(), if self.admin.new_is_admin { "admin" } else { "user" });
                        self.admin.action.start(ui.ctx(), move || org::admin_create_user(&username, &name, &password, role).map(|user| tr!("Account “{}” created. Give them their username and first password.", user.username)));
                    }
                });
                theme::small(ui, &p, t("Give the person their username and this first password. Passwords are stored only as a one-way hash: nobody, including administrators, can read them back."));
            });

            theme::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    theme::h2(ui, &p, t("Accounts"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.admin.users_task.running() {
                            ui.spinner();
                        } else if ui.small_button(t("Refresh")).clicked() {
                            self.admin.loaded = false;
                        }
                        ui.add(egui::TextEdit::singleline(&mut self.admin.filter).hint_text(t("Search by name")).desired_width(200.0));
                    });
                });
                let wanted = self.admin.filter.trim().to_lowercase();
                let shown: Vec<User> = self.admin.users.iter().filter(|u| wanted.is_empty() || u.username.to_lowercase().contains(&wanted) || u.display_name.to_lowercase().contains(&wanted)).cloned().collect();
                if shown.is_empty() {
                    theme::muted(ui, &p, if self.admin.loaded { t("No account matches.") } else { t("Loading…") });
                }
                // Only the rows in view are drawn, so long lists stay quick.
                let row_height = 34.0;
                egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show_rows(ui, row_height, shown.len(), |ui, range| {
                    for user in &shown[range] {
                        ui.horizontal(|ui| {
                            ui.set_height(row_height - 8.0);
                            ui.add_sized([190.0, 20.0], egui::Label::new(RichText::new(&user.display_name).color(if user.disabled { p.faint } else { p.ink })).truncate());
                            ui.add_sized([130.0, 20.0], egui::Label::new(RichText::new(&user.username).monospace().size(12.5).color(p.muted)).truncate());
                            if user.disabled {
                                theme::tag(ui, "disabled", p.bad, p.bad.gamma_multiply(0.16));
                            } else if user.is_admin() {
                                theme::tag(ui, "admin", p.accent_ink, p.accent);
                            }
                            theme::small(ui, &p, if user.last_seen.is_empty() { t("never signed in").to_string() } else { tr!("last active {}", user.last_seen) });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(RichText::new(t("Delete")).color(p.bad)).clicked() {
                                    self.confirm = Some(Confirm { question: tr!("Delete the account “{}” and its stored conversations? This cannot be undone.", user.display_name), action: ConfirmAction::DeleteAccount(user.id) });
                                }
                                if ui.small_button(if user.disabled { t("Enable") } else { t("Disable") }).on_hover_text(t("A disabled account cannot sign in; its conversations are kept")).clicked() {
                                    let change = UserChange { id: user.id, disabled: Some(!user.disabled), ..Default::default() };
                                    let done = if user.disabled { t("Account enabled.") } else { t("Account disabled and signed out everywhere.") };
                                    self.admin.action.start(ui.ctx(), move || org::admin_update_user(&change).map(|_| done.to_string()));
                                }
                                if ui.small_button(t("New password")).clicked() {
                                    self.admin.reset = Some((user.id, org::suggest_password()));
                                }
                                if ui.small_button(tr!("Conversations ({})", user.chats)).clicked() {
                                    self.admin.viewing = Some(user.clone());
                                    self.admin.chats.clear();
                                    self.admin.chat = None;
                                    let id = user.id;
                                    self.admin.chats_task.start(ui.ctx(), move || org::admin_chats(id));
                                }
                            });
                        });
                        if let Some((id, password)) = self.admin.reset.as_mut().filter(|(id, _)| *id == user.id) {
                            let id = *id;
                            let mut close = false;
                            ui.horizontal(|ui| {
                                theme::small(ui, &p, t("New password:"));
                                ui.add(egui::TextEdit::singleline(password).font(egui::TextStyle::Monospace).desired_width(160.0));
                                if theme::primary(ui, &p, t("Set"), password.chars().count() >= 8).clicked() {
                                    let change = UserChange { id, password: Some(password.clone()), ..Default::default() };
                                    self.admin.action.start(ui.ctx(), move || org::admin_update_user(&change).map(|_| t("Password changed. The person is signed out everywhere and must use the new one.").to_string()));
                                    close = true;
                                }
                                if ui.small_button(t("Cancel")).clicked() {
                                    close = true;
                                }
                            });
                            if close {
                                self.admin.reset = None;
                            }
                        }
                    }
                });
            });
            theme::small(ui, &p, t("People are told on the sign-in screen that administrators can read the conversations of their organisation account. Mail, documents and pictures stay on each person's own PC and are not stored here."));
        });
    }

    /// One account's stored conversations, read-only.
    fn admin_conversations(&mut self, ui: &mut egui::Ui, user: &User) {
        let p = self.palette;
        theme::page(ui, |ui| {
            if ui.small_button(t("‹ All accounts")).clicked() {
                self.admin.viewing = None;
                return;
            }
            theme::eyebrow(ui, &p, "management");
            theme::title(ui, &p, &user.display_name, &tr!("{} · {} · created {} · {} requests", user.username, if user.is_admin() { "administrator" } else { "user" }, user.created_at, user.requests));

            if let Some(chat) = self.admin.chat.clone() {
                if ui.small_button(t("‹ Conversations")).clicked() {
                    self.admin.chat = None;
                    return;
                }
                theme::card(ui, &p, |ui| {
                    theme::h2(ui, &p, &chat.title);
                    theme::small(ui, &p, tr!("Model: {}", chat.model));
                    for message in &chat.messages {
                        ui.add_space(6.0);
                        let mine = message.role == "user";
                        ui.label(RichText::new(if mine { user.display_name.as_str() } else { t("Assistant") }).monospace().size(12.0).color(p.faint));
                        ui.add(egui::Label::new(RichText::new(&message.content).color(if mine { p.ink } else { p.muted })).wrap());
                    }
                });
                return;
            }

            theme::card(ui, &p, |ui| {
                if self.admin.chats_task.running() || self.admin.chat_task.running() {
                    ui.spinner();
                } else if self.admin.chats.is_empty() {
                    theme::muted(ui, &p, t("No conversations stored for this account."));
                }
                for summary in self.admin.chats.clone() {
                    ui.horizontal(|ui| {
                        if ui.link(RichText::new(&summary.title)).clicked() {
                            let (user_id, chat_id) = (user.id, summary.id.clone());
                            self.admin.chat_task.start(ui.ctx(), move || org::admin_chat(user_id, &chat_id));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            theme::small(ui, &p, tr!("{} · {} messages", summary.updated_at, summary.messages));
                        });
                    });
                }
            });
        });
    }

    fn admin_housekeeping(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.admin.unlock.take() {
            match result {
                Ok(_) => {
                    self.admin.unlocked = true;
                    self.admin.error.clear();
                }
                Err(error) => self.admin.error = error,
            }
        }
        if let Some(result) = self.admin.action.take() {
            match result {
                Ok(message) => {
                    self.toast(message);
                    self.admin.new_username.clear();
                    self.admin.new_name.clear();
                    self.admin.new_password = org::suggest_password();
                    self.admin.new_is_admin = false;
                    self.admin.loaded = false;
                }
                Err(error) => self.toast(error),
            }
        }
        if let Some(result) = self.admin.users_task.take() {
            match result {
                Ok(users) => {
                    self.admin.users = users;
                    self.admin.error.clear();
                }
                Err(error) => self.admin.error = error,
            }
        }
        if let Some(result) = self.admin.chats_task.take() {
            match result {
                Ok(chats) => self.admin.chats = chats,
                Err(error) => self.toast(error),
            }
        }
        if let Some(result) = self.admin.chat_task.take() {
            match result {
                Ok(chat) => self.admin.chat = Some(chat),
                Err(error) => self.toast(error),
            }
        }
        let allowed = !org::is_server() || self.admin.unlocked;
        if allowed && !self.admin.loaded && !self.admin.users_task.running() {
            self.admin.loaded = true;
            self.admin.users_task.start(ctx, org::admin_users);
        }
    }
}
