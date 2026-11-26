//! The home screen: the day at a glance (today's agenda, mail waiting for
//! an answer), a box to ask the assistant anything, and the usual tools.
use super::agenda_view::{self, colours, long_date, times};
use super::theme;
use crate::agenda::{self, Occurrence};
use crate::app::{App, Slot, View};
use crate::i18n::t;
use crate::tr;
use eframe::egui::{self, Margin, RichText, Stroke};
use std::time::Instant;

pub struct HomeUi {
    pub input: String,
    today: Vec<Occurrence>,
    load: Slot<Vec<agenda::Entry>>,
    loaded_at: Option<Instant>,
    /// Mail waiting for an answer: (sender, summary or subject).
    waiting: Vec<(String, String)>,
}

impl HomeUi {
    pub fn new() -> Self {
        Self { input: String::new(), today: Vec::new(), load: Slot::new(), loaded_at: None, waiting: Vec::new() }
    }

    pub fn reload(&mut self) {
        self.loaded_at = None;
    }
}

const SUGGESTIONS: [&str; 4] = ["Draft a traffic order for the Christmas market", "Prepare the agenda of the next council meeting", "Answer a resident's request", "Find a time for a meeting next week"];

impl App {
    /// Start a new conversation with this message and show it.
    pub fn ask_assistant(&mut self, ctx: &egui::Context, text: String) {
        if self.chat_models().is_empty() {
            self.toast(t("Install a model first, under This PC & models."));
            self.view = View::Pc;
            return;
        }
        self.new_chat();
        self.input = text;
        self.send_message(ctx);
    }

    pub fn home_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        // Today's agenda and mail, refreshed now and then.
        if self.home.loaded_at.map_or(true, |at| at.elapsed().as_secs() > 30) && !self.home.load.running() {
            self.home.loaded_at = Some(Instant::now());
            let day = agenda_view::today();
            self.home.load.start(&ctx, move || agenda::list(day, day));
            self.home.waiting = crate::mail::inbox().into_iter().filter(|m| m.needs_reply && !m.replied).take(3).map(|m| (m.sender().to_string(), if m.summary.is_empty() { m.subject.clone() } else { m.summary.clone() })).collect();
        }
        if let Some(Ok(entries)) = self.home.load.take() {
            let day = agenda_view::today();
            self.home.today = agenda::occurrences(&entries, day, day);
        }

        let mut open_tool = None;
        let mut ask = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let side = ((ui.available_width() - 1120.0) / 2.0).max(0.0) + 36.0;
            egui::Frame::none().inner_margin(Margin { left: side, right: side, top: 34.0, bottom: 48.0 }).show(ui, |ui| {
                // ---- greeting
                {
                    {
                        ui.label(RichText::new(long_date(agenda_view::today())).size(15.0).color(p.muted));
                        let first_name = self.settings.account_name.split_whitespace().next().unwrap_or("").to_string();
                        let hello = if first_name.is_empty() { t("Hello").to_string() } else { tr!("Hello {}", first_name) };
                        ui.label(RichText::new(hello).font(theme::bold(34.0)).color(p.ink));
                        let count = self.home.today.len();
                        let line = match (count, self.home.waiting.len()) {
                            (0, 0) => t("Nothing in the agenda today.").to_string(),
                            (n, 0) => tr!("{} in the agenda today.", n),
                            (0, m) => tr!("Nothing in the agenda today, {} messages waiting for an answer.", m),
                            (n, m) => tr!("{} in the agenda today and {} messages waiting for an answer.", n, m),
                        };
                        ui.label(RichText::new(line).size(16.5).color(p.ink));
                    }
                    ui.add_space(6.0);
                    egui::Frame::none().fill(p.accent_soft).rounding(99.0).inner_margin(Margin::symmetric(14.0, 7.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                        let (shield, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                        super::icons::draw(ui.painter(), shield, super::icons::Icon::Shield, egui::Color32::from_rgb(0x1d, 0x46, 0x33));
                        ui.label(RichText::new(t("Your data stays at the town hall")).font(theme::bold(14.0)).color(egui::Color32::from_rgb(0x1d, 0x46, 0x33)));
                        });
                    });
                }
                ui.add_space(20.0);

                // ---- ask anything
                theme::card(ui, &p, |ui| {
                    ui.label(RichText::new(t("What can I do for you?")).font(theme::bold(22.0)).color(p.ink));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let id = egui::Id::new("home_ask");
                        let enter = ui.memory(|m| m.has_focus(id)) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let field = egui::TextEdit::singleline(&mut self.home.input).id(id).hint_text(t("Write as you would to a colleague…")).font(egui::FontId::proportional(17.0)).margin(Margin::symmetric(12.0, 10.0)).desired_width(ui.available_width() - 210.0);
                        ui.add(field);
                        let ready = !self.home.input.trim().is_empty();
                        let button = egui::Button::new(RichText::new(t("Ask the assistant")).font(theme::bold(15.5)).color(p.accent_ink)).fill(p.accent).rounding(12.0);
                        if (ui.add_enabled(ready, button.min_size(egui::vec2(190.0, 44.0))).clicked() || enter) && ready {
                            ask = Some(std::mem::take(&mut self.home.input));
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(t("For example:")).color(p.muted));
                        for suggestion in SUGGESTIONS {
                            let chip = egui::Button::new(t(suggestion)).fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).rounding(99.0);
                            if ui.add(chip).clicked() {
                                self.home.input = t(suggestion).to_string();
                            }
                        }
                    });
                });
                ui.add_space(10.0);

                // ---- the day, the mail, the tools
                ui.columns(3, |columns| {
                    theme::card(&mut columns[0], &p, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t("Today")).font(theme::bold(19.0)).color(p.ink));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.link(RichText::new(t("Open the agenda")).font(theme::bold(14.5)).color(p.accent)).clicked() {
                                    self.agenda.day = agenda_view::today();
                                    self.view = View::Agenda;
                                }
                            });
                        });
                        if self.home.today.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(t("Nothing in the agenda today.")).color(p.muted));
                            if ui.button(t("Add an event")).clicked() {
                                self.view = View::Agenda;
                                self.new_agenda_entry(agenda_view::today(), None);
                            }
                        }
                        for occurrence in &self.home.today {
                            ui.separator();
                            ui.horizontal(|ui| {
                                let (_, bar, _) = colours(&occurrence.entry.agenda);
                                ui.add_sized([64.0, 20.0], egui::Label::new(RichText::new(times(&occurrence.entry).split(" – ").next().unwrap_or("").to_string()).font(theme::bold(14.5))));
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 20.0), egui::Sense::hover());
                                ui.painter().circle_filled(rect.center(), 5.0, bar);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&occurrence.entry.title).font(theme::bold(15.0)));
                                    if !occurrence.entry.location.is_empty() {
                                        ui.label(RichText::new(&occurrence.entry.location).size(14.0).color(p.muted));
                                    }
                                });
                            });
                        }
                    });
                    theme::card(&mut columns[1], &p, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t("To answer")).font(theme::bold(19.0)).color(p.ink));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.link(RichText::new(t("Open the mail")).font(theme::bold(14.5)).color(p.accent)).clicked() {
                                    self.view = View::Mail;
                                }
                            });
                        });
                        if self.home.waiting.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(t("No message waiting for an answer.")).color(p.muted));
                        }
                        for (sender, summary) in &self.home.waiting {
                            ui.separator();
                            ui.label(RichText::new(sender).font(theme::bold(15.0)));
                            ui.label(RichText::new(summary).size(14.5).color(p.ink));
                        }
                    });
                    theme::card(&mut columns[2], &p, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t("Frequent tools")).font(theme::bold(19.0)).color(p.ink));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.link(RichText::new(t("All tools")).font(theme::bold(14.5)).color(p.accent)).clicked() {
                                    self.view = View::Tools;
                                }
                            });
                        });
                        ui.add_space(2.0);
                        let tools = super::tools_view::tools();
                        for (index, tool) in tools.iter().enumerate().take(4) {
                            let (fill, _, ink) = colours(tool.colour);
                            let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::click());
                            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                            let painter = ui.painter();
                            if response.hovered() {
                                painter.rect_filled(row, 12.0, p.paper);
                            }
                            let tile = egui::Rect::from_min_size(egui::pos2(row.left() + 6.0, row.center().y - 18.0), egui::vec2(36.0, 36.0));
                            super::icons::tile(painter, tile, tool.icon, fill, ink);
                            painter.text(egui::pos2(tile.right() + 14.0, row.center().y), egui::Align2::LEFT_CENTER, tool.title, theme::bold(15.0), p.ink);
                            let arrow = egui::Rect::from_center_size(egui::pos2(row.right() - 16.0 + if response.hovered() { 3.0 } else { 0.0 }, row.center().y), egui::vec2(16.0, 16.0));
                            super::icons::draw(painter, arrow, super::icons::Icon::Arrow, p.faint);
                            if response.clicked() {
                                open_tool = Some(index);
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                self.where_data_lives(ui);
            });
        });
        if let Some(index) = open_tool {
            self.open_tool(index);
        }
        if let Some(text) = ask {
            self.ask_assistant(&ctx, text);
        }
    }
}
