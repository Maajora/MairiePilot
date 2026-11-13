//! "This PC & models": the hardware check, the recommendation, and what is installed.
use super::theme::{self, Palette};
use crate::app::{App, Confirm, ConfirmAction, PullState};
use crate::catalog::{Choice, Focus, Role};
use crate::hardware::Profile;
use crate::ollama;
use eframe::egui::{self, RichText, Stroke};
use std::sync::atomic::Ordering;
use crate::i18n::t;
use crate::tr;

/// What the user asked for on this screen during one frame.
enum Action {
    Install(String),
    Cancel(String),
    ChatWith(String),
    Remove(String),
    Measure(String),
}

impl App {
    pub fn pc_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let mut actions: Vec<Action> = Vec::new();

        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, t("this pc"));
            if self.settings.remote() {
                theme::small(ui, &p, tr!("Models run on {}. This page shows that computer.", self.settings.remote_name));
            }
            theme::title(ui, &p, t("This PC & models"), t("What this computer can run, and the model that suits it best."));

            if self.runtime.checked && self.chat_models().is_empty() {
                self.getting_started(ui);
            }

            match &self.profile {
                None => {
                    theme::card(ui, &p, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(t("Looking at this PC…"));
                        });
                    });
                }
                Some(profile) => {
                    let mut rescan = false;
                    theme::card(ui, &p, |ui| rescan = hardware_card(ui, &p, profile));
                    if rescan {
                        self.scan_hardware(ui.ctx());
                    }
                }
            }

            if self.runtime.checked && !self.runtime.running {
                self.runtime_notice(ui);
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                theme::h2(ui, &p, t("Recommended for this PC"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let before = self.focus;
                    egui::ComboBox::from_id_salt("focus")
                        .selected_text(if self.focus == Focus::General { t("For everyday assistance") } else { t("For programming") })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.focus, Focus::General, t("For everyday assistance"));
                            ui.selectable_value(&mut self.focus, Focus::Coding, t("For programming"));
                        });
                    if self.focus != before {
                        self.recompute_recommendation();
                    }
                });
            });

            if let Some(rec) = &self.recommendation {
                if rec.recommended.is_none() {
                    theme::card(ui, &p, |ui| {
                        ui.label(t("No model in the catalog fits this PC's memory. Closing other applications or adding memory would help."));
                    });
                }
                for (role, choice) in rec.headline() {
                    self.pick_card(ui, role, choice, &mut actions);
                }
                if !rec.others.is_empty() {
                    theme::card(ui, &p, |ui| {
                        egui::CollapsingHeader::new(RichText::new(tr!("{} more models that fit", rec.others.len())).strong()).id_salt("others").show(ui, |ui| {
                            egui::Grid::new("others_grid").num_columns(5).striped(false).spacing([18.0, 8.0]).show(ui, |ui| {
                                for heading in [t("Model"), t("Size"), t("Est. speed"), t("Licence"), ""] {
                                    theme::small(ui, &p, heading);
                                }
                                ui.end_row();
                                for choice in &rec.others {
                                    ui.horizontal(|ui| {
                                        ui.hyperlink_to(&choice.name, choice.url());
                                        theme::small(ui, &p, choice.quant.as_str());
                                        if !choice.curated {
                                            ui.label(RichText::new("new").size(11.5).color(p.muted)).on_hover_text(t("Found automatically among popular recent releases; not hand-picked"));
                                        }
                                    });
                                    ui.label(format!("{} GB", choice.size_gb));
                                    ui.label(tr!("~{} tok/s", choice.speed));
                                    ui.label(&choice.license);
                                    self.install_control(ui, choice, true, &mut actions);
                                    ui.end_row();
                                }
                            });
                        });
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    theme::small(ui, &p, tr!("Ranked by how well each model fits this PC's memory, its size, release date and adoption on Hugging Face. Speeds are estimates until you test a model. Catalog from {}.", rec.catalog_date));
                    if self.catalog_task.running() {
                        ui.spinner();
                        theme::small(ui, &p, t("Checking Hugging Face…"));
                    } else if ui.link(RichText::new(t("Refresh from Hugging Face")).size(13.0)).clicked() {
                        self.catalog_task.start(ui.ctx(), || crate::catalog::refresh(|_| {}));
                    }
                });
            }

            ui.add_space(14.0);
            theme::h2(ui, &p, t("Installed models"));
            if self.runtime.models.is_empty() {
                theme::muted(ui, &p, t("Nothing installed yet."));
            } else {
                theme::card(ui, &p, |ui| self.installed_table(ui, &mut actions));
            }
        });

        for action in actions {
            match action {
                Action::Install(name) => self.start_pull(ui.ctx(), name),
                Action::Cancel(name) => {
                    if let Some(pull) = self.pulls.lock().unwrap().remove(&name) {
                        pull.cancel.store(true, Ordering::Relaxed);
                    }
                }
                Action::ChatWith(name) => {
                    self.settings.default_model = name;
                    self.save_settings();
                    self.new_chat();
                }
                Action::Remove(name) => {
                    self.confirm = Some(Confirm { question: tr!("Remove {} from this PC?", self.model_label(&name)), action: ConfirmAction::DeleteModel(name) });
                }
                Action::Measure(name) => {
                    self.speeds.lock().unwrap().insert(name.clone(), None);
                    let (speeds, ctx) = (self.speeds.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        let result = ollama::benchmark(&name);
                        speeds.lock().unwrap().insert(name, Some(result));
                        ctx.request_repaint();
                    });
                }
            }
        }
    }

    /// The three steps from a fresh install to the first conversation.
    fn getting_started(&self, ui: &mut egui::Ui) {
        let p = self.palette;
        let downloading = !self.pulls.lock().unwrap().is_empty();
        let steps = [
            (self.runtime.running, t("Install the engine"), t("Ollama is the free program that runs AI models on your computer. Use the button below, then come back: this page notices by itself.")),
            (false, t("Install a model"), if downloading { t("Downloading… you can keep using your computer meanwhile.") } else { t("A model is the AI itself. Press Install on the recommended one below; it is a large download, done once.") }),
            (false, t("Start chatting"), t("When the model is installed, press “Chat with it”. Everything then runs on this computer, without internet.")),
        ];
        theme::card(ui, &p, |ui| {
            theme::h2(ui, &p, t("Getting started"));
            // The first step not yet done is the one to do now.
            let current = steps.iter().position(|(done, _, _)| !done).unwrap_or(0);
            for (i, (done, title, text)) in steps.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    let (mark, colour) = if *done { ("✓".to_string(), p.good) } else { ((i + 1).to_string(), if i == current { p.ink } else { p.faint }) };
                    ui.add_sized([22.0, 22.0], egui::Label::new(RichText::new(mark).size(16.0).color(colour)));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(*title).color(if i == current || *done { p.ink } else { p.faint }));
                        if i == current {
                            theme::small(ui, &p, *text);
                        }
                    });
                });
            }
        });
    }

    fn runtime_notice(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        egui::Frame::none().fill(p.accent_soft).rounding(18.0).inner_margin(20.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.settings.remote() {
                ui.label(RichText::new(tr!("{} is not reachable right now.", self.settings.remote_name)).strong());
                ui.label(t("Check that the computer is on, that LocalPilot is open there with sharing turned on, and that both are on the same network. To go back to this PC's own AI, use the Connections page."));
            } else if self.runtime.installed {
                ui.label(RichText::new(t("The model runtime is installed but not running.")).strong());
                ui.horizontal(|ui| {
                    if self.starting_runtime.running() {
                        ui.spinner();
                        ui.label(t("Starting…"));
                    } else if theme::primary(ui, &p, t("Start runtime"), true).clicked() {
                        self.starting_runtime.start(ui.ctx(), || Ok(ollama::start()));
                    }
                });
            } else {
                ui.label(RichText::new(t("One thing to install first: Ollama, the free runtime that runs the models.")).strong());
                ui.label(if cfg!(windows) {
                    t("Download and run the installer, or run \"winget install Ollama.Ollama\" in a terminal.")
                } else if cfg!(target_os = "macos") {
                    t("Download the app, or run \"brew install ollama\" in a terminal.")
                } else {
                    t("Run this in a terminal:  curl -fsSL https://ollama.com/install.sh | sh")
                });
                ui.horizontal(|ui| {
                    if theme::primary(ui, &p, t("Get Ollama"), true).clicked() {
                        let _ = open::that("https://ollama.com/download");
                    }
                    theme::small(ui, &p, t("This page notices by itself once Ollama is running."));
                });
            }
        });
        ui.add_space(6.0);
    }

    fn pick_card(&self, ui: &mut egui::Ui, role: Role, choice: &Choice, actions: &mut Vec<Action>) {
        let p = self.palette;
        let main = role == Role::Recommended;
        let stroke = if main { Stroke::new(1.5_f32, p.ink) } else { Stroke::NONE };
        egui::Frame::none().fill(p.surface).stroke(stroke).rounding(18.0).inner_margin(egui::Margin::symmetric(22.0, 20.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let label = match role {
                Role::Recommended => t("Recommended"),
                Role::Quality => t("Highest quality that fits"),
                Role::Fastest => t("Fastest"),
            };
            if main {
                theme::tag(ui, label, p.accent_ink, p.accent);
            } else {
                theme::tag(ui, label, p.muted, p.code);
            }
            ui.label(RichText::new(&choice.name).size(22.0));
            ui.label(&choice.why);
            ui.add_space(2.0);
            theme::skills(ui, &p, &choice.skills);
            ui.add_space(2.0);
            let people = self.profile.as_ref().map(|profile| crate::hardware::simultaneous(profile, choice.size_gb, self.settings.context_length)).unwrap_or(1);
            egui::Grid::new(("pick_facts", &choice.repo)).num_columns(2).spacing([18.0, 4.0]).show(ui, |ui| {
                theme::small(ui, &p, t("Speed"));
                ui.label(t(crate::hardware::speed_in_words(choice.speed as f64)));
                ui.end_row();
                theme::small(ui, &p, t("Download"));
                ui.label(tr!("{} GB, once. After that it works without internet.", choice.size_gb));
                ui.end_row();
                theme::small(ui, &p, t("Shared use"));
                ui.label(if people <= 1 { t("One person at a time").to_string() } else { tr!("About {} people can use it at the same time", people) });
                ui.end_row();
            });
            egui::CollapsingHeader::new(RichText::new(t("Technical details")).size(13.0).color(p.muted)).id_salt(("pick_details", &choice.repo)).show(ui, |ui| {
                let size = match choice.active_b {
                    Some(active) => tr!("{} billion parameters ({} active)", choice.params_b, active),
                    None => tr!("{} billion parameters", choice.params_b),
                };
                for fact in [
                    size,
                    tr!("Compression: {}", choice.quant),
                    tr!("Needs about {} GB of memory while running", choice.need_gb),
                    tr!("Estimated speed: {} tokens per second", choice.speed),
                    tr!("Licence: {}", choice.license),
                    tr!("Released {}", choice.created_at),
                ] {
                    theme::small(ui, &p, fact);
                }
                ui.hyperlink_to(RichText::new(tr!("{} on Hugging Face", choice.publisher)).size(13.0), choice.url());
            });
            ui.add_space(2.0);
            self.install_control(ui, choice, false, actions);
        });
        ui.add_space(4.0);
    }

    /// Install button, download progress, or "Installed", as appropriate.
    fn install_control(&self, ui: &mut egui::Ui, choice: &Choice, compact: bool, actions: &mut Vec<Action>) {
        let p = self.palette;
        let name = choice.ollama_name();
        if self.is_installed(&name) {
            ui.horizontal(|ui| {
                theme::tag(ui, t("Installed"), p.good, p.good.gamma_multiply(0.16));
                if !compact && ui.button(t("Chat with it")).clicked() {
                    actions.push(Action::ChatWith(name.clone()));
                }
            });
            return;
        }
        let pulls = self.pulls.lock().unwrap();
        match pulls.get(&name) {
            Some(pull) if matches!(pull.state, PullState::Downloading) => {
                let fraction = if pull.total > 0 { pull.done as f32 / pull.total as f32 } else { 0.0 };
                if compact {
                    ui.label(format!("{:.0}%", fraction * 100.0));
                    return;
                }
                ui.add(egui::ProgressBar::new(fraction).desired_height(6.0).fill(p.accent));
                ui.horizontal(|ui| {
                    if pull.total > 0 {
                        theme::small(ui, &p, tr!("{} of {} GB · {}%", format!("{:.1}", pull.done as f64 / 1e9), format!("{:.1}", pull.total as f64 / 1e9), format!("{:.0}", fraction * 100.0)));
                    } else {
                        theme::small(ui, &p, pull.step.as_str());
                    }
                    if ui.small_button(t("Cancel")).clicked() {
                        actions.push(Action::Cancel(name.clone()));
                    }
                });
            }
            other => {
                if let Some(PullState::Failed(error)) = other.map(|pull| &pull.state) {
                    ui.label(RichText::new(error).size(13.0).color(p.bad));
                }
                let text = if compact { t("Install").to_string() } else { tr!("Install · {} GB", choice.size_gb) };
                let clicked = if compact { ui.add_enabled(self.runtime.running, egui::Button::new(text)).clicked() } else { theme::primary(ui, &p, &text, self.runtime.running).clicked() };
                if clicked {
                    actions.push(Action::Install(name.clone()));
                }
            }
        }
    }

    fn installed_table(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let p = self.palette;
        let speeds = self.speeds.lock().unwrap();
        egui::Grid::new("installed").num_columns(6).spacing([22.0, 10.0]).show(ui, |ui| {
            for heading in [t("Model"), t("What it can do"), t("Size"), t("At the same time"), t("Measured speed"), ""] {
                theme::small(ui, &p, heading);
            }
            ui.end_row();
            for model in &self.runtime.models {
                ui.horizontal(|ui| {
                    ui.label(self.model_label(&model.name));
                    if model.name == self.settings.default_model {
                        theme::tag(ui, "default", p.accent, p.accent_soft);
                    }
                });
                if model.is_helper() {
                    theme::small(ui, &p, "—");
                } else {
                    ui.vertical(|ui| {
                        ui.set_max_width(250.0);
                        theme::skills(ui, &p, &crate::skills::of_installed(&model.name, &model.capabilities));
                    });
                }
                ui.label(format!("{} GB", model.size_gb));
                // How many conversations this model can hold at once here.
                match (&self.profile, model.is_helper()) {
                    (Some(profile), false) => {
                        let hint = t("Estimated from memory: the model is loaded once, and each conversation in progress needs some more. The runtime answers a few at the very same moment (4 by default); the others wait briefly for their turn.");
                        match crate::hardware::simultaneous(profile, model.size_gb, self.settings.context_length) {
                            0 => ui.label(RichText::new(t("too large for this computer")).size(13.0).color(p.bad)).on_hover_text(hint),
                            1 => ui.label(t("1 person")).on_hover_text(hint),
                            n => ui.label(tr!("about {} people", n)).on_hover_text(hint),
                        };
                    }
                    _ => theme::small(ui, &p, "—"),
                }
                match (model.is_helper(), speeds.get(&model.name)) {
                    (true, _) => theme::small(ui, &p, t("document search helper")),
                    (_, Some(None)) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            theme::small(ui, &p, t("Testing…"));
                        });
                    }
                    (_, Some(Some(Ok(speed)))) => {
                        ui.label(t(crate::hardware::speed_in_words(*speed))).on_hover_text(tr!("{} tokens per second", speed));
                    }
                    (_, Some(Some(Err(error)))) => {
                        ui.label(RichText::new(error).size(13.0).color(p.bad));
                    }
                    (_, None) => theme::small(ui, &p, "—"),
                }
                ui.horizontal(|ui| {
                    if !model.is_helper() && ui.small_button(t("Test speed")).clicked() {
                        actions.push(Action::Measure(model.name.clone()));
                    }
                    if ui.small_button(RichText::new(t("Remove")).color(p.bad)).clicked() {
                        actions.push(Action::Remove(model.name.clone()));
                    }
                });
                ui.end_row();
            }
        });
    }
}

/// Score ring, verdict and the measured specs. Returns true if "Scan again" was clicked.
fn hardware_card(ui: &mut egui::Ui, p: &Palette, profile: &Profile) -> bool {
    let mut rescan = false;
    ui.horizontal(|ui| {
        score_ring(ui, p, profile.score);
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 110.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t(profile.tier)).size(24.0));
                theme::tag(ui, &tr!("{} GB usable for AI", profile.budget_gb), p.accent, p.accent_soft);
            });
            ui.label(t(profile.tier_summary));
            for note in &profile.notes {
                theme::small(ui, p, note.as_str());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            rescan = ui.button(t("Scan again")).clicked();
        });
    });
    ui.add_space(4.0);
    ui.separator();
    let specs = &profile.specs;
    let gpus = specs.gpus.iter().map(|g| if g.vram_gb > 0.0 { format!("{} ({} GB)", g.name, g.vram_gb) } else { g.name.clone() }).collect::<Vec<_>>().join(", ");
    let rows = [
        (t("Processor"), tr!("{} · {} threads", specs.cpu_brand, specs.cpu_threads)),
        (t("Memory"), format!("{} GB", specs.ram_gb)),
        (t("Graphics"), if gpus.is_empty() { t("None detected").to_string() } else { gpus }),
        (t("AI runs on"), t(profile.accelerator.label()).to_string()),
        (t("Free disk space"), specs.disk_free_gb.map(|g| format!("{g} GB")).unwrap_or_else(|| t("Unknown").to_string())),
        (t("System"), specs.os_name.clone()),
    ];
    egui::Grid::new("specs").num_columns(4).spacing([26.0, 8.0]).show(ui, |ui| {
        for pair in rows.chunks(2) {
            for (label, value) in pair {
                theme::small(ui, p, *label);
                ui.label(value);
            }
            ui.end_row();
        }
    });
    rescan
}

fn score_ring(ui: &mut egui::Ui, p: &Palette, score: u32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(100.0, 100.0), egui::Sense::hover());
    let painter = ui.painter();
    let (centre, radius) = (rect.center(), 42.0);
    painter.circle_stroke(centre, radius, Stroke::new(9.0_f32, p.code));
    // The filled part of the ring, drawn clockwise from the top.
    let sweep = score as f32 / 100.0 * std::f32::consts::TAU;
    let points: Vec<egui::Pos2> = (0..=64)
        .map(|i| {
            let angle = -std::f32::consts::FRAC_PI_2 + sweep * i as f32 / 64.0;
            centre + radius * egui::vec2(angle.cos(), angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(9.0_f32, p.accent)));
    painter.text(centre - egui::vec2(0.0, 6.0), egui::Align2::CENTER_CENTER, score.to_string(), egui::FontId::proportional(28.0), p.ink);
    painter.text(centre + egui::vec2(0.0, 16.0), egui::Align2::CENTER_CENTER, t("AI score"), egui::FontId::proportional(11.0), p.muted);
}
