//! The town hall's tools: one card per everyday task (orders, council
//! meetings, hall bookings, civil registry…). Each asks a few questions,
//! then hands the assistant a precise request built from the answers, so
//! nobody has to know how to word it.
use super::agenda_view::colours;
use super::icons::{self, Icon};
use super::theme;
use crate::app::App;
use crate::i18n::t;
use crate::tr;
use eframe::egui::{self, Margin, RichText, Sense, Stroke};

pub struct Field {
    pub label: &'static str,
    pub hint: &'static str,
    pub multiline: bool,
}

pub struct Tool {
    pub title: &'static str,
    pub summary: &'static str,
    /// The agenda whose colour the card takes.
    pub colour: &'static str,
    pub icon: Icon,
    /// "acts", "residents" or "communication".
    pub group: &'static str,
    pub fields: Vec<Field>,
    /// The first line of the request: also the conversation's title.
    pub request: &'static str,
    /// How the assistant should go about it.
    pub guidance: &'static str,
}

fn field(label: &'static str, hint: &'static str, multiline: bool) -> Field {
    Field { label, hint, multiline }
}

/// Every tool, in the current language.
pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            title: t("Municipal orders"),
            summary: t("Drafts an order from your earlier ones: traffic, parking, works, events."),
            colour: "technical",
            icon: Icon::Order,
            group: "acts",
            fields: vec![field(t("Subject"), t("e.g. closing rue de l'Église for the Christmas market"), false), field(t("Place"), "", false), field(t("Dates and times"), "", false), field(t("Other details"), "", true)],
            request: t("Draft a municipal order."),
            guidance: t("Start from similar orders in my documents and name the file you used. Write the full text, ready to sign: title, recitals, numbered articles, place, date and signature block. Leave the order number as [to complete] and write [to check] after any legal reference you are not sure of; never invent one."),
        },
        Tool {
            title: t("Council meetings"),
            summary: t("Agenda, notice to councillors and minutes, from your notes."),
            colour: "council",
            icon: Icon::Council,
            group: "acts",
            fields: vec![field(t("What to prepare"), t("agenda, notice, minutes…"), false), field(t("Meeting date and time"), "", false), field(t("Items or notes"), "", true)],
            request: t("Help me prepare the municipal council meeting."),
            guidance: t("Follow the format of earlier council documents in my documents if there are any, and name them. Number the agenda items. For minutes, keep to what my notes say and mark anything missing as [to complete]."),
        },
        Tool {
            title: t("Hall bookings"),
            summary: t("Checks the agenda, drafts the rental agreement and plans the inventory check."),
            colour: "halls",
            icon: Icon::Hall,
            group: "residents",
            fields: vec![field(t("Hall"), t("e.g. village hall"), false), field(t("Date and times"), "", false), field(t("Booked by"), "", false), field(t("Notes"), "", true)],
            request: t("A community hall booking."),
            guidance: t("Look in the agenda for anything already booked at that time and tell me. If it is free, offer to add the booking to the Community halls agenda, then draft a short rental agreement from any model in my documents, with [to complete] for the price and deposit if you do not find them."),
        },
        Tool {
            title: t("Civil registry"),
            summary: t("Lists the documents for a wedding, a PACS or a recognition, and books the appointment."),
            colour: "registry",
            icon: Icon::Rings,
            group: "residents",
            fields: vec![field(t("Procedure"), t("wedding, PACS, recognition…"), false), field(t("People concerned"), "", false), field(t("Preferred date"), "", false)],
            request: t("Prepare a civil registry file."),
            guidance: t("Give the checklist of documents to ask for, from my documents when they cover it, and mark anything you are not sure of as [to check]. Then offer an appointment in the Civil registry agenda at a free time, and draft a short message to the people concerned."),
        },
        Tool {
            title: t("Letters to residents"),
            summary: t("A clear, courteous answer to a request. You read it before it goes."),
            colour: "desk",
            icon: Icon::Letter,
            group: "residents",
            fields: vec![field(t("Resident"), "", false), field(t("Their request"), "", true), field(t("Our answer, in a few words"), "", true)],
            request: t("Write a letter to a resident on behalf of the town hall."),
            guidance: t("Courteous, simple words, short paragraphs. Include the date, the subject, the greeting and a signature block for the mayor. Do not promise anything my answer does not say."),
        },
        Tool {
            title: t("Planning applications"),
            summary: t("Follows applications, time limits and missing documents."),
            colour: "technical",
            icon: Icon::Plan,
            group: "acts",
            fields: vec![field(t("Kind of application"), t("building permit, prior declaration…"), false), field(t("Applicant and address"), "", false), field(t("Filed on"), "", false), field(t("Notes"), "", true)],
            request: t("Follow up a planning application."),
            guidance: t("List the steps and the dates to watch. Give time limits only when my documents state them, otherwise write [to check]. If documents are missing, draft the letter asking for them."),
        },
        Tool {
            title: t("Newsletter & notices"),
            summary: t("The mayor's word, posters and public notices, in the town's own tone."),
            colour: "halls",
            icon: Icon::Megaphone,
            group: "communication",
            fields: vec![field(t("Subject"), "", false), field(t("Where it will appear"), t("notice board, newsletter, website…"), false), field(t("Key facts"), "", true)],
            request: t("Write a notice for residents."),
            guidance: t("Warm and clear, the key facts first (what, when, where), short enough to read on a notice board. Give a short and a longer version."),
        },
        Tool {
            title: t("Search the archives"),
            summary: t("Finds a decision or an order in your folders and on the NAS, and names the file."),
            colour: "council",
            icon: Icon::Search,
            group: "communication",
            fields: vec![field(t("What are you looking for?"), "", true)],
            request: t("Search my documents."),
            guidance: t("Answer only from my documents and name each file you rely on. If nothing matches, say so and suggest other words to search for."),
        },
    ]
}

/// The request handed to the assistant: what is asked, the answers given, how to go about it.
pub fn request(tool: &Tool, answers: &[String]) -> String {
    let lines: Vec<String> = tool.fields.iter().zip(answers).filter(|(_, answer)| !answer.trim().is_empty()).map(|(field, answer)| format!("- {} : {}", field.label, answer.trim())).collect();
    if lines.is_empty() {
        format!("{}\n\n{}", tool.request, tool.guidance)
    } else {
        format!("{}\n\n{}\n\n{}", tool.request, lines.join("\n"), tool.guidance)
    }
}

#[derive(Default)]
pub struct ToolsUi {
    /// The tool whose form is open, and the answers typed so far.
    pub open: Option<usize>,
    pub answers: Vec<String>,
    pub filter: &'static str,
}

impl App {
    /// Open a tool's form, from this screen or from the home screen.
    pub fn open_tool(&mut self, index: usize) {
        let count = tools().get(index).map_or(0, |tool| tool.fields.len());
        self.tools.open = Some(index);
        self.tools.answers = vec![String::new(); count];
        self.view = crate::app::View::Tools;
    }

    pub fn tools_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let all = tools();
        self.tool_form(ui.ctx(), &all);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let side = ((ui.available_width() - 1180.0) / 2.0).max(0.0) + 32.0;
            egui::Frame::none().inner_margin(Margin { left: side, right: side, top: 30.0, bottom: 48.0 }).show(ui, |ui| {
                ui.label(RichText::new(t("Town hall tools")).font(theme::bold(32.0)).color(p.ink));
                ui.add_space(2.0);
                ui.label(RichText::new(t("Each tool does one task of the town hall with your own models and documents. It shows you the result before anything is saved or sent.")).size(17.0).color(p.muted));
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    for (group, label) in [("", t("All")), ("acts", t("Acts & council")), ("residents", t("Residents")), ("communication", t("Communication"))] {
                        let on = self.tools.filter == group;
                        let button = egui::Button::new(RichText::new(label).font(if on { theme::bold(15.0) } else { egui::FontId::proportional(15.0) }).color(if on { p.accent_ink } else { p.ink })).fill(if on { p.accent } else { p.surface }).rounding(99.0);
                        if ui.add(button).clicked() {
                            self.tools.filter = group;
                        }
                    }
                });
                ui.add_space(16.0);

                let shown: Vec<(usize, &Tool)> = all.iter().enumerate().filter(|(_, tool)| self.tools.filter.is_empty() || tool.group == self.tools.filter).collect();
                // Every card the same size, in as many columns as fit.
                let gap = 18.0;
                let per_row = ((ui.available_width() + gap) / (250.0 + gap)).floor().clamp(1.0, 4.0) as usize;
                let card_width = ((ui.available_width() - gap * (per_row as f32 - 1.0)) / per_row as f32).floor();
                let mut open = None;
                for row in shown.chunks(per_row) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (index, tool) in row {
                            if tool_card(ui, &p, tool, egui::vec2(card_width, 236.0)) {
                                open = Some(*index);
                            }
                        }
                    });
                    ui.add_space(gap);
                }
                if let Some(index) = open {
                    self.open_tool(index);
                }

                ui.add_space(8.0);
                self.where_data_lives(ui);
            });
        });
    }

    /// Where the models, conversations and agenda are kept, in plain words.
    pub fn where_data_lives(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        theme::card(ui, &p, |ui| {
            ui.label(RichText::new(t("Where your data is")).font(theme::bold(20.0)).color(p.ink));
            ui.add_space(4.0);
            let place = if self.settings.remote() {
                tr!("On {}, the town hall's server. This PC sends it your questions over the office network and keeps your mail and documents here.", self.settings.remote_name)
            } else if self.settings.share_enabled {
                t("On this computer, which is the town hall's server: the other PCs of the office use its AI, accounts and agenda.").to_string()
            } else {
                t("On this computer: the AI model, the conversations, the agenda and the index of your documents.").to_string()
            };
            ui.label(place);
            ui.add_space(2.0);
            ui.label(RichText::new(t("Nothing is sent to an outside service to answer you. Only the mail and calendars you choose to connect are reached over the internet.")).color(p.muted));
        });
    }

    fn tool_form(&mut self, ctx: &egui::Context, all: &[Tool]) {
        let p = self.palette;
        let Some(index) = self.tools.open else { return };
        let Some(tool) = all.get(index) else {
            self.tools.open = None;
            return;
        };
        let mut close = false;
        let mut send = false;
        egui::Window::new(tool.title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, -20.0]).frame(egui::Frame::window(&ctx.style()).inner_margin(22.0)).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(tool.summary).color(p.muted));
            ui.add_space(4.0);
            for (field, answer) in tool.fields.iter().zip(self.tools.answers.iter_mut()) {
                theme::field_label(ui, &p, field.label);
                let edit = if field.multiline { egui::TextEdit::multiline(answer).desired_rows(3) } else { egui::TextEdit::singleline(answer) };
                ui.add(edit.hint_text(field.hint).desired_width(f32::INFINITY));
            }
            ui.add_space(10.0);
            if self.chat_models().is_empty() {
                ui.label(RichText::new(t("Install a model first, under This PC & models.")).color(p.bad));
            }
            let filled = self.tools.answers.iter().any(|a| !a.trim().is_empty());
            ui.horizontal(|ui| {
                if theme::primary(ui, &p, t("Prepare with the assistant"), filled && !self.chat_models().is_empty()).clicked() {
                    send = true;
                }
                if ui.button(t("Cancel")).clicked() {
                    close = true;
                }
            });
        });
        if send {
            let text = request(tool, &self.tools.answers);
            self.tools.open = None;
            self.ask_assistant(ctx, text);
        } else if close {
            self.tools.open = None;
        }
    }
}

pub fn group_label(group: &str) -> &'static str {
    match group {
        "acts" => t("Acts & council"),
        "residents" => t("Residents"),
        _ => t("Communication"),
    }
}

/// One tool on the screen, the whole card clickable; true when clicked.
fn tool_card(ui: &mut egui::Ui, p: &theme::Palette, tool: &Tool, size: egui::Vec2) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let painter = ui.painter();
    let (fill, bar, ink) = colours(tool.colour);
    if hovered {
        painter.add(egui::epaint::Shadow { offset: egui::vec2(0.0, 6.0), blur: 22.0, spread: 0.0, color: egui::Color32::from_black_alpha(22) }.as_shape(rect, egui::Rounding::same(18.0)));
    }
    painter.rect_filled(rect, 18.0, p.surface);
    painter.rect_stroke(rect, 18.0, Stroke::new(1.0_f32, if hovered { bar.gamma_multiply(0.6) } else { p.line }));

    let pad = 22.0;
    let inner = rect.shrink(pad);
    let tile = egui::Rect::from_min_size(inner.min, egui::vec2(46.0, 46.0));
    icons::tile(painter, tile, tool.icon, fill, ink);
    painter.text(egui::pos2(inner.right(), tile.center().y), egui::Align2::RIGHT_CENTER, group_label(tool.group).to_uppercase(), theme::bold(11.0), p.faint);

    let text = |text: &str, font: egui::FontId, colour: egui::Color32, rows: usize| {
        let mut job = egui::text::LayoutJob::simple(text.to_string(), font, colour, inner.width());
        job.wrap = egui::text::TextWrapping { max_width: inner.width(), max_rows: rows, break_anywhere: false, overflow_character: Some('…') };
        ui.fonts(|f| f.layout_job(job))
    };
    let title = text(tool.title, theme::bold(18.0), p.ink, 1);
    let mut y = tile.bottom() + 16.0;
    let title_height = title.size().y;
    painter.galley(egui::pos2(inner.left(), y), title, p.ink);
    y += title_height + 6.0;
    painter.galley(egui::pos2(inner.left(), y), text(tool.summary, egui::FontId::proportional(14.5), p.muted, 3), p.muted);

    // The footer: a thin rule, then the action.
    let footer = rect.bottom() - 50.0;
    painter.hline((rect.left() + pad)..=(rect.right() - pad), footer, Stroke::new(1.0_f32, p.code));
    let label = painter.text(egui::pos2(inner.left(), footer + 25.0), egui::Align2::LEFT_CENTER, t("Get started"), theme::bold(15.0), p.accent);
    let shift = if hovered { 4.0 } else { 0.0 };
    let arrow = egui::Rect::from_center_size(egui::pos2(label.right() + 16.0 + shift, label.center().y), egui::vec2(18.0, 18.0));
    icons::draw(painter, arrow, Icon::Arrow, p.accent);
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_lists_only_what_was_answered_between_the_ask_and_the_method() {
        crate::i18n::set(crate::i18n::Language::English);
        let all = tools();
        let order = &all[0];
        let answers = vec!["Closing rue de l'Église".to_string(), String::new(), "Sunday 29 November, 7:00–14:00".to_string(), "  ".to_string()];
        let text = request(order, &answers);
        assert!(text.starts_with("Draft a municipal order.\n\n- Subject : Closing rue de l'Église\n- Dates and times : Sunday 29 November, 7:00–14:00\n\n"));
        assert!(!text.contains("Place :"));
        assert!(text.contains("[to complete]"));
    }

    #[test]
    fn every_tool_has_questions_and_a_known_colour() {
        for tool in tools() {
            assert!(!tool.fields.is_empty(), "{}", tool.title);
            assert!(crate::agenda::AGENDAS.iter().any(|a| a.0 == tool.colour), "{}", tool.title);
            assert!(["acts", "residents", "communication"].contains(&tool.group));
        }
    }
}
