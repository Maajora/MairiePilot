//! "Personas & training": turn a general model into a specialist.
use super::theme;
use crate::app::{App, Confirm, ConfirmAction, PersonaForm};
use crate::finetune::{self, Example, JobStatus, Persona, TrainRequest, TEMPLATES};
use eframe::egui::{self, RichText};
use std::sync::atomic::Ordering;
use crate::i18n::t;
use crate::tr;

impl PersonaForm {
    fn apply_template(&mut self, index: usize) {
        let template = &TEMPLATES[index];
        self.template = index;
        self.system = template.system.to_string();
        self.temperature = template.temperature;
        self.examples = template.example.iter().map(|(user, assistant)| Example { user: user.to_string(), assistant: assistant.to_string() }).collect();
        // Suggest the template's name unless the user has typed their own.
        if self.name.is_empty() || TEMPLATES.iter().any(|t| t.name == self.name) {
            self.name = template.name.to_string();
        }
    }

    fn load(&mut self, persona: &Persona) {
        self.editing = Some(persona.name.clone());
        self.name = persona.display_name.clone();
        self.base = persona.base.clone();
        self.system = persona.system.clone();
        self.temperature = persona.temperature;
        self.examples = persona.examples.clone();
    }

    fn clear(&mut self) {
        self.editing = None;
        self.name.clear();
        self.apply_template(0);
    }

    fn ready_examples(&self) -> usize {
        self.examples.iter().filter(|e| e.complete()).count()
    }
}

impl App {
    pub fn personas_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        self.personas_housekeeping(ui.ctx());

        // Personas are built on real models, not on other personas.
        let bases: Vec<String> = self.chat_models().into_iter().filter(|m| !self.personas.iter().any(|x| x.name == m.trim_end_matches(":latest"))).collect();

        theme::page(ui, |ui| {
            theme::eyebrow(ui, &p, "personas");
            theme::title(ui, &p, t("Personas & training"), t("Turn a general model into a specialist: a secretary, a support agent, an editor…"));
            if bases.is_empty() {
                theme::card(ui, &p, |ui| {
                    ui.label(t("Install a model first, on the “This PC & models” page."));
                });
                return;
            }
            if !bases.contains(&self.form.base) {
                self.form.base = if bases.contains(&self.settings.default_model) { self.settings.default_model.clone() } else { bases[0].clone() };
            }
            if self.form.system.is_empty() && self.form.name.is_empty() && self.form.editing.is_none() && self.form.examples.is_empty() {
                self.form.apply_template(0);
            }

            self.persona_list(ui);
            self.persona_editor(ui, &bases);
            self.training_card(ui);
        });
    }

    fn personas_housekeeping(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.persona_task.take() {
            match result {
                Ok(persona) => {
                    self.toast(tr!("“{}” is ready — pick it in the chat's model list.", persona.display_name));
                    self.form.clear();
                    self.models_changed.store(true, Ordering::Relaxed);
                }
                Err(error) => self.toast(error),
            }
        }
        if let Some(result) = self.draft_task.take() {
            match result {
                Ok(examples) if examples.is_empty() => self.toast(t("The model did not produce usable examples; try again.")),
                Ok(examples) => self.form.examples.extend(examples),
                Err(error) => self.toast(error),
            }
        }
        if let Some(Ok(plan)) = self.plan_task.take() {
            if self.form.train_base.is_empty() {
                self.form.train_base = plan.recommended.unwrap_or("").to_string();
            }
            self.plan = Some(plan);
        }
        if self.plan.is_none() && !self.plan_task.running() {
            if let Some(profile) = self.profile.clone() {
                self.plan_task.start(ctx, move || Ok(finetune::plan(&profile)));
            }
        }
        // A finished training run adds a model to the list.
        if let Some(training) = &self.training {
            let status = training.job.lock().unwrap().status.clone();
            if status == JobStatus::Running {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else if status == JobStatus::Done && !self.personas.iter().any(|x| x.trained && x.display_name == training.job.lock().unwrap().display_name) {
                self.models_changed.store(true, Ordering::Relaxed);
            }
        }
    }

    fn persona_list(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        if self.personas.is_empty() {
            return;
        }
        let mut edit = None;
        let mut chat_with = None;
        let mut delete = None;
        theme::card(ui, &p, |ui| {
            egui::Grid::new("personas").num_columns(4).spacing([22.0, 10.0]).show(ui, |ui| {
                for heading in [t("Name"), t("Built on"), t("Examples"), ""] {
                    theme::small(ui, &p, heading);
                }
                ui.end_row();
                for persona in &self.personas {
                    ui.horizontal(|ui| {
                        ui.label(&persona.display_name);
                        if persona.trained {
                            theme::tag(ui, "trained", p.accent, p.accent_soft);
                        } else {
                            theme::tag(ui, "persona", p.muted, p.code);
                        }
                    });
                    ui.label(RichText::new(persona.base.trim_start_matches("hf.co/")).size(13.0));
                    ui.label(persona.examples.len().to_string());
                    ui.horizontal(|ui| {
                        if ui.small_button(t("Chat")).clicked() {
                            chat_with = Some(format!("{}:latest", persona.name));
                        }
                        if !persona.trained && ui.small_button(t("Edit")).clicked() {
                            edit = Some(persona.clone());
                        }
                        if ui.small_button(RichText::new(t("Delete")).color(p.bad)).clicked() {
                            delete = Some(persona.clone());
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some(persona) = edit {
            self.form.load(&persona);
        }
        if let Some(model) = chat_with {
            self.settings.default_model = model;
            self.save_settings();
            self.new_chat();
        }
        if let Some(persona) = delete {
            self.confirm = Some(Confirm { question: tr!("Delete “{}”?", persona.display_name), action: ConfirmAction::DeletePersona(persona.name) });
        }
    }

    fn persona_editor(&mut self, ui: &mut egui::Ui, bases: &[String]) {
        let p = self.palette;
        let labels: Vec<String> = bases.iter().map(|b| self.model_label(b)).collect();
        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                let heading = match &self.form.editing {
                    Some(_) => tr!("Edit “{}”", self.form.name),
                    None => t("New persona").to_string(),
                };
                theme::h2(ui, &p, &heading);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(t("Clear form")).clicked() {
                        self.form.clear();
                    }
                });
            });

            let half = (ui.available_width() - 16.0) / 2.0;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    theme::field_label(ui, &p, t("Start from"));
                    let mut chosen = self.form.template;
                    egui::ComboBox::from_id_salt("template").width(half).selected_text(t(TEMPLATES[chosen].label)).show_ui(ui, |ui| {
                        for (i, template) in TEMPLATES.iter().enumerate() {
                            ui.selectable_value(&mut chosen, i, t(template.label));
                        }
                    });
                    if chosen != self.form.template {
                        self.form.apply_template(chosen);
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    theme::field_label(ui, &p, t("Name"));
                    ui.add(egui::TextEdit::singleline(&mut self.form.name).hint_text(t("e.g. Office secretary")).desired_width(half));
                });
            });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    theme::field_label(ui, &p, t("Built on"));
                    let current = bases.iter().position(|b| *b == self.form.base).unwrap_or(0);
                    egui::ComboBox::from_id_salt("persona_base").width(half).selected_text(&labels[current]).show_ui(ui, |ui| {
                        for (base, label) in bases.iter().zip(&labels) {
                            ui.selectable_value(&mut self.form.base, base.clone(), label);
                        }
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    theme::field_label(ui, &p, t("Style"));
                    let style = |warmth: f64| if warmth <= 0.3 { t("Precise and consistent") } else if warmth >= 0.8 { t("Creative and varied") } else { t("Balanced") };
                    egui::ComboBox::from_id_salt("temperature").width(half).selected_text(style(self.form.temperature)).show_ui(ui, |ui| {
                        for value in [0.2, 0.5, 0.9] {
                            ui.selectable_value(&mut self.form.temperature, value, style(value));
                        }
                    });
                });
            });

            theme::field_label(ui, &p, t("Instructions"));
            ui.add(egui::TextEdit::multiline(&mut self.form.system).hint_text(t("Describe the role: who it is, what it does, how it should write, what it must never do.")).desired_rows(8).desired_width(f32::INFINITY));

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t("example exchanges")).monospace().size(12.0).color(p.faint));
                theme::small(ui, &p, t("— show it what a good answer looks like"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.draft_task.running() {
                        theme::small(ui, &p, t("Drafting… (up to a minute)"));
                        ui.spinner();
                    } else if ui.small_button(t("Draft 6 with AI")).on_hover_text(t("Let the model propose examples from the instructions; review and correct them before saving")).clicked() {
                        if self.form.system.trim().is_empty() {
                            self.toast(t("Write the instructions first."));
                        } else {
                            let (model, system, existing) = (self.form.base.clone(), self.form.system.clone(), self.form.examples.clone());
                            self.draft_task.start(ui.ctx(), move || finetune::draft_examples(&model, &system, 6, &existing));
                        }
                    }
                    if ui.small_button(t("Add example")).clicked() {
                        self.form.examples.push(Example::default());
                    }
                });
            });

            let mut remove = None;
            for (i, example) in self.form.examples.iter_mut().enumerate() {
                egui::Frame::none().stroke(egui::Stroke::new(1.0_f32, p.line)).rounding(14.0).inner_margin(12.0).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let width = (ui.available_width() - 64.0) / 2.0;
                        ui.add(egui::TextEdit::multiline(&mut example.user).hint_text(t("What someone asks")).desired_rows(3).desired_width(width));
                        ui.add(egui::TextEdit::multiline(&mut example.assistant).hint_text(t("The ideal answer")).desired_rows(3).desired_width(width));
                        if ui.small_button("×").on_hover_text(t("Remove example")).clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                self.form.examples.remove(i);
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if self.persona_task.running() {
                    ui.spinner();
                    ui.label(t("Creating…"));
                } else if theme::primary(ui, &p, t("Save persona"), !self.form.name.trim().is_empty()).clicked() {
                    let persona = Persona {
                        name: self.form.editing.clone().unwrap_or_default(),
                        display_name: self.form.name.clone(),
                        trained: false,
                        base: self.form.base.clone(),
                        system: self.form.system.clone(),
                        examples: self.form.examples.clone(),
                        temperature: self.form.temperature,
                    };
                    self.persona_task.start(ui.ctx(), move || finetune::save_persona(persona));
                }
                theme::small(ui, &p, t("Ready in a few seconds. It then appears in the chat's model list."));
            });
        });
    }

    fn training_card(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let ready = self.form.ready_examples();
        theme::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, &p, t("Go further: train a model on your examples"));
                theme::tag(ui, t("Experimental"), p.muted, p.code);
            });
            theme::muted(ui, &p, t("A persona tells a model how to behave. Training changes the model itself so the behaviour is built in — worth it when you have many examples (50 or more) of exactly how answers should look. It takes a while, and trains a smaller model than your chat model, so for most uses a persona on a larger model gives better answers."));

            if self.settings.remote() {
                theme::muted(ui, &p, tr!("Training runs on the computer that hosts the AI. Open MairiePilot on {} to train a model; personas can be created from here.", self.settings.remote_name));
                return;
            }
            let Some(plan) = self.plan.clone() else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t("Checking what this PC can train…"));
                });
                return;
            };
            egui::Grid::new("train_facts").num_columns(2).spacing([26.0, 6.0]).show(ui, |ui| {
                theme::small(ui, &p, t("Trains on"));
                ui.label(plan.device);
                ui.end_row();
                theme::small(ui, &p, t("Python"));
                ui.label(match &plan.python {
                    Some(version) => tr!("Found ({})", version),
                    None => t("Not found — install Python 3.10 or newer from python.org").to_string(),
                });
                ui.end_row();
                theme::small(ui, &p, t("Your examples"));
                ui.label(format!("{ready}{}", if ready < 8 { t(" (at least 8 needed)") } else if ready < 50 { t(" (more is better)") } else { "" }));
                ui.end_row();
            });

            let running = self.training.as_ref().is_some_and(|t| t.job.lock().unwrap().status == JobStatus::Running);
            if plan.recommended.is_none() {
                theme::muted(ui, &p, t("This PC does not have enough memory to train a model. Personas work on any PC."));
            } else {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("train_base").width(230.0).selected_text(self.form.train_base.split('/').next_back().unwrap_or("")).show_ui(ui, |ui| {
                        for (repo, fits) in &plan.bases {
                            let short = repo.split('/').next_back().unwrap_or(repo);
                            let label = if *fits { short.to_string() } else { tr!("{} — too large to train on this PC", short) };
                            ui.add_enabled_ui(*fits, |ui| ui.selectable_value(&mut self.form.train_base, repo.to_string(), label));
                        }
                    });
                    egui::ComboBox::from_id_salt("epochs").width(100.0).selected_text(tr!("{} passes", self.form.train_epochs)).show_ui(ui, |ui| {
                        for passes in [2u32, 3, 5] {
                            ui.selectable_value(&mut self.form.train_epochs, passes, tr!("{} passes", passes));
                        }
                    });
                    let can_start = plan.python.is_some() && ready >= 8 && !running && !self.form.name.trim().is_empty();
                    if theme::primary(ui, &p, t("Start training"), can_start).clicked() {
                        let request = TrainRequest {
                            display_name: self.form.name.clone(),
                            base_repo: self.form.train_base.clone(),
                            system: self.form.system.clone(),
                            examples: self.form.examples.clone(),
                            epochs: self.form.train_epochs,
                        };
                        let ctx = ui.ctx().clone();
                        if let Some(profile) = self.profile.clone() {
                            match finetune::start_training(request, profile, move || ctx.request_repaint()) {
                                Ok(handle) => self.training = Some(handle),
                                Err(error) => self.toast(error),
                            }
                        }
                    }
                });
                if plan.slow {
                    theme::small(ui, &p, t("Without a supported GPU, training runs on the processor and can take hours."));
                }
                theme::small(ui, &p, t("The first run downloads the training tools (about 1 GB) and the base model. Uses the name, instructions and examples from the form above."));
            }

            let mut dismiss = false;
            if let Some(training) = &self.training {
                let job = training.job.lock().unwrap();
                ui.add_space(4.0);
                ui.separator();
                match &job.status {
                    JobStatus::Running => {
                        let bar = egui::ProgressBar::new(job.percent.unwrap_or(0.0) / 100.0).desired_height(6.0).fill(p.accent).animate(job.percent.is_none());
                        ui.add(bar);
                        ui.horizontal(|ui| {
                            let mut line = crate::i18n::t_dyn(&job.phase).into_owned();
                            if job.phase == "Training" && !job.detail.is_empty() {
                                line.push_str(&format!(" · {}", job.detail));
                            }
                            theme::small(ui, &p, line);
                            if ui.small_button(t("Cancel")).clicked() {
                                training.cancel.store(true, Ordering::Relaxed);
                            }
                        });
                        log_box(ui, &p, &job.log, 8);
                    }
                    JobStatus::Done => {
                        ui.horizontal(|ui| {
                            theme::tag(ui, t("Finished"), p.good, p.good.gamma_multiply(0.16));
                            ui.label(tr!("“{}” is ready — pick it in the chat's model list.", job.display_name));
                            dismiss = ui.small_button("OK").clicked();
                        });
                    }
                    JobStatus::Failed(error) => {
                        ui.label(RichText::new(tr!("Training failed: {}", error)).color(p.bad));
                        log_box(ui, &p, &job.log, 20);
                        dismiss = ui.small_button(t("Dismiss")).clicked();
                    }
                    JobStatus::Cancelled => {
                        ui.horizontal(|ui| {
                            theme::muted(ui, &p, t("Training was cancelled."));
                            dismiss = ui.small_button("OK").clicked();
                        });
                    }
                }
            }
            if dismiss {
                self.training = None;
            }
        });
    }
}

/// The last lines of a job's output, for the curious and for troubleshooting.
fn log_box(ui: &mut egui::Ui, p: &theme::Palette, log: &[String], lines: usize) {
    if log.is_empty() {
        return;
    }
    let tail = log[log.len().saturating_sub(lines)..].join("\n");
    egui::Frame::none().fill(p.code).rounding(12.0).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(tail).monospace().size(12.0).color(p.muted)).wrap());
    });
}
