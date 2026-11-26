//! The application window: shared state, background work, and the sidebar.
//! Each screen lives in its own file under `ui/`.
use crate::ui::theme::{self, Palette};
use crate::ui::mail_view::MailState;
use crate::{catalog, chat, finetune, hardware, ollama, share, store};
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::i18n::t;
use crate::tr;

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Home,
    Agenda,
    Tools,
    Chat,
    Mail,
    Admin,
    Pc,
    Knowledge,
    Connections,
    Personas,
    Settings,
}

/// Work done off the interface thread, with a place for its result.
pub enum Task<T> {
    Idle,
    Running,
    Done(Result<T, String>),
}

pub struct Slot<T>(Arc<Mutex<Task<T>>>);

impl<T: Send + 'static> Slot<T> {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Task::Idle)))
    }

    pub fn running(&self) -> bool {
        matches!(*self.0.lock().unwrap(), Task::Running)
    }

    /// Start `work` in the background unless it is already running.
    pub fn start(&self, ctx: &egui::Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) {
        let mut state = self.0.lock().unwrap();
        if matches!(*state, Task::Running) {
            return;
        }
        *state = Task::Running;
        let (slot, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = work();
            *slot.lock().unwrap() = Task::Done(result);
            ctx.request_repaint();
        });
    }

    /// The result, once, when the work has finished.
    pub fn take(&self) -> Option<Result<T, String>> {
        let mut state = self.0.lock().unwrap();
        if matches!(*state, Task::Done(_)) {
            if let Task::Done(result) = std::mem::replace(&mut *state, Task::Idle) {
                return Some(result);
            }
        }
        None
    }
}

/// What is known about the model runtime.
#[derive(Default)]
pub struct Runtime {
    pub checked: bool,
    pub running: bool,
    pub installed: bool,
    pub version: String,
    pub models: Vec<ollama::Installed>,
}

pub enum PullState {
    Downloading,
    Failed(String),
}

/// A model download in progress.
pub struct Pull {
    pub done: u64,
    pub total: u64,
    pub step: String,
    pub state: PullState,
    pub cancel: Arc<AtomicBool>,
}

/// Something finished being read in the background for the next message.
pub enum Incoming {
    Picture(Result<String, String>),
    Document(Result<chat::Attachment, String>),
    /// A message for the user, e.g. that the clipboard held nothing to paste.
    Notice(String),
}

/// A question the user must answer before something is removed.
pub struct Confirm {
    pub question: String,
    pub action: ConfirmAction,
}

pub enum ConfirmAction {
    DeleteModel(String),
    DeleteChat(String),
    RemoveFolder(String),
    DeleteAccount(i64),
    DeletePersona(String),
    DeleteAgendaEntry(String),
}

/// The "add to calendar" review window.
pub struct CalendarUi {
    pub task: Slot<Vec<crate::calendar::Event>>,
    /// Events found, each with its "include" tick.
    pub events: Vec<(bool, crate::calendar::Event)>,
    pub open: bool,
}

/// State of the organisation cards on the Connections page.
pub struct SharingUi {
    pub peers: Vec<share::Peer>,
    pub searched: bool,
    pub search: Slot<Vec<share::Peer>>,
    /// (address, session, server name, account) once signed in.
    pub connect: Slot<(String, String, String, crate::org::User)>,
    pub chosen: Option<share::Peer>,
    pub address: String,
    pub username: String,
    pub password: String,
    pub error: String,
    /// The first administrator, when creating the organisation on the server.
    pub admin_username: String,
    pub admin_name: String,
    pub admin_password: String,
    pub create: Slot<()>,
}

/// The persona being written on the "Personas & training" screen.
pub struct PersonaForm {
    /// Ollama name when editing an existing persona.
    pub editing: Option<String>,
    pub template: usize,
    pub name: String,
    pub base: String,
    pub system: String,
    pub temperature: f64,
    pub examples: Vec<finetune::Example>,
    pub train_base: String,
    pub train_epochs: u32,
}

pub struct App {
    pub view: View,
    pub palette: Palette,
    pub logo: egui::TextureHandle,
    dark: Option<bool>,
    pub settings: store::Settings,

    pub runtime: Runtime,
    runtime_task: Slot<Runtime>,
    runtime_checked_at: Instant,
    /// Set by background work when the list of models has changed.
    pub models_changed: Arc<AtomicBool>,
    pub starting_runtime: Slot<bool>,

    pub profile: Option<hardware::Profile>,
    pub profile_task: Slot<hardware::Profile>,
    pub catalog: catalog::Catalog,
    pub catalog_task: Slot<catalog::Catalog>,
    pub focus: catalog::Focus,
    pub recommendation: Option<catalog::Recommendation>,
    pub pulls: Arc<Mutex<HashMap<String, Pull>>>,
    /// Measured tokens/second per model; None while measuring.
    pub speeds: Arc<Mutex<HashMap<String, Option<Result<f64, String>>>>>,

    pub chats: Vec<chat::ChatInfo>,
    pub chat: Option<chat::Chat>,
    pub input: String,
    pub live: Option<chat::Handle>,
    pub markdown: egui_commonmark::CommonMarkCache,
    pub focus_input: bool,

    pub folder_input: String,
    pub folder_error: String,

    pub op_url: String,
    pub op_token: String,
    pub op_test: Slot<String>,
    pub op_message: Option<Result<String, String>>,

    pub personas: Vec<finetune::Persona>,
    pub form: PersonaForm,
    pub persona_task: Slot<finetune::Persona>,
    pub draft_task: Slot<Vec<finetune::Example>>,
    pub plan: Option<finetune::Plan>,
    pub plan_task: Slot<finetune::Plan>,
    pub training: Option<finetune::JobHandle>,

    pub mail: MailState,
    /// Pictures waiting to be sent with the next message.
    pub attachments: Vec<String>,
    /// Documents waiting to be sent with the next message, and those still being read.
    pub documents: Vec<chat::Attachment>,
    pub incoming: Arc<Mutex<Vec<Incoming>>>,
    pub thumbnails: HashMap<u64, egui::TextureHandle>,
    pub calendar: CalendarUi,
    /// Access to the Mac's calendars: ("granted" / "denied" / "undetermined", calendars that accept events, the default one).
    pub mac_calendar: Option<(String, Vec<String>, Option<String>)>,
    pub mac_calendar_task: Slot<(String, Vec<String>, Option<String>)>,
    /// A browser sign-in in progress, and what it is for.
    pub signin: Slot<(crate::oauth::Provider, crate::oauth::Identity)>,
    pub signin_cancel: Arc<AtomicBool>,
    pub signin_for_mail: bool,
    /// Scroll position asked for at launch, and for how many frames it has been applied.
    pub start_scrolled: Option<(f32, u32)>,
    /// The provider whose one-time setup steps are being shown.
    pub signin_setup: Option<crate::oauth::Provider>,
    /// Which Microsoft accounts the registration accepts: (personal, work and school).
    pub ms_accounts: Option<Result<(bool, bool), String>>,
    pub ms_check: Slot<(bool, bool)>,
    pub sharing: SharingUi,
    pub admin: crate::ui::admin_view::AdminUi,
    /// Whether this computer holds an organisation (checked at start and after creating one).
    pub org_exists: bool,

    pub agenda: crate::ui::agenda_view::AgendaUi,
    pub home: crate::ui::home_view::HomeUi,
    pub tools: crate::ui::tools_view::ToolsUi,

    pub confirm: Option<Confirm>,
    toast: Option<(String, Instant)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = store::settings();
        crate::i18n::set(crate::i18n::Language::from_code(&settings.language));
        theme::install_fonts(&cc.egui_ctx);
        let app = Self {
            view: View::Home,
            palette: Palette::of(false),
            logo: theme::texture(&cc.egui_ctx, "logo", include_bytes!("../assets/brand/logo-mark.png")),
            dark: None,
            runtime: Runtime::default(),
            runtime_task: Slot::new(),
            runtime_checked_at: Instant::now(),
            models_changed: Arc::new(AtomicBool::new(false)),
            starting_runtime: Slot::new(),
            profile: None,
            profile_task: Slot::new(),
            catalog: catalog::load(),
            catalog_task: Slot::new(),
            focus: catalog::Focus::General,
            recommendation: None,
            pulls: Default::default(),
            speeds: Default::default(),
            chats: chat::list(),
            chat: None,
            input: String::new(),
            live: None,
            markdown: Default::default(),
            focus_input: true,
            folder_input: String::new(),
            folder_error: String::new(),
            op_url: settings.openproject_url.clone(),
            op_token: String::new(),
            op_test: Slot::new(),
            op_message: None,
            personas: finetune::personas(),
            form: PersonaForm {
                editing: None,
                template: 0,
                name: String::new(),
                base: String::new(),
                system: String::new(),
                temperature: 0.5,
                examples: Vec::new(),
                train_base: String::new(),
                train_epochs: 3,
            },
            persona_task: Slot::new(),
            draft_task: Slot::new(),
            plan: None,
            plan_task: Slot::new(),
            training: None,
            mail: MailState::new(),
            attachments: Vec::new(),
            documents: Vec::new(),
            incoming: Default::default(),
            thumbnails: HashMap::new(),
            calendar: CalendarUi { task: Slot::new(), events: Vec::new(), open: false },
            mac_calendar: None,
            mac_calendar_task: Slot::new(),
            signin: Slot::new(),
            signin_cancel: Default::default(),
            signin_for_mail: false,
            start_scrolled: None,
            signin_setup: None,
            ms_accounts: None,
            ms_check: Slot::new(),
            sharing: SharingUi { peers: Vec::new(), searched: false, search: Slot::new(), connect: Slot::new(), chosen: None, address: String::new(), username: String::new(), password: String::new(), error: String::new(), admin_username: String::new(), admin_name: String::new(), admin_password: String::new(), create: Slot::new() },
            admin: crate::ui::admin_view::AdminUi::new(),
            org_exists: crate::org::exists(),
            agenda: crate::ui::agenda_view::AgendaUi::new(),
            home: crate::ui::home_view::HomeUi::new(),
            tools: Default::default(),
            confirm: None,
            toast: None,
            settings,
        };
        let mut app = app;
        app.apply_arguments();
        app.scan_hardware(&cc.egui_ctx);
        app.check_calendar_access(&cc.egui_ctx, false);
        // Calendar access granted before there was a choice of calendars meant the Mac's.
        if app.settings.calendar_source.is_empty() && app.settings.calendar_enabled && crate::mac_calendar::available() {
            app.settings.calendar_source = "mac".into();
            app.save_settings();
        }
        // On the organisation's server, start answering the other computers.
        if app.settings.share_enabled && !app.settings.remote() && app.org_exists {
            if let Err(error) = share::start() {
                app.toast(error);
            }
        }
        // Calendar access granted before there was a choice of calendars meant the Mac's.
        if app.settings.calendar_source.is_empty() && app.settings.calendar_enabled && crate::mac_calendar::available() {
            app.settings.calendar_source = "mac".into();
            app.save_settings();
        }
        app.refresh_runtime(&cc.egui_ctx);
        // Bring the model runtime up if it is installed but not running.
        app.starting_runtime.start(&cc.egui_ctx, || Ok(ollama::start()));
        app
    }

    /// Command-line options: `--view <screen>` opens on that screen,
    /// `--chat <id>` opens a saved conversation, and `--scroll <points>`
    /// opens the screen scrolled down by that much.
    fn apply_arguments(&mut self) {
        let args: Vec<String> = std::env::args().collect();
        let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
        if let Some(view) = value("--view") {
            self.view = match view.as_str() {
                "pc" => View::Pc,
                "documents" => View::Knowledge,
                "connections" => View::Connections,
                "personas" => View::Personas,
                "settings" => View::Settings,
                "mail" => View::Mail,
                "management" => View::Admin,
                "home" => View::Home,
                "agenda" => View::Agenda,
                "tools" => View::Tools,
                _ => View::Chat,
            };
        }
        if let Some(offset) = value("--scroll").and_then(|v| v.parse::<f32>().ok()) {
            self.start_scrolled = Some((offset, 0));
        }
        if let Some(id) = value("--chat") {
            self.chat = chat::load(id);
        }
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        // Messages from other parts of the app are translated when they are known phrases.
        self.toast = Some((crate::i18n::t_dyn(&text.into()).into_owned(), Instant::now()));
    }

    pub fn refresh_runtime(&self, ctx: &egui::Context) {
        self.runtime_task.start(ctx, || {
            let status = ollama::status();
            let mut models = if status.running { ollama::list().unwrap_or_default() } else { Vec::new() };
            for model in models.iter_mut().filter(|m| !m.is_helper()) {
                model.capabilities = ollama::capabilities(&model.name);
            }
            Ok(Runtime { checked: true, running: status.running, installed: status.installed, version: status.version, models })
        });
    }

    /// Measure the computer that runs the models: this one, or the one
    /// whose AI this PC is using.
    pub fn scan_hardware(&self, ctx: &egui::Context) {
        let settings = self.settings.clone();
        self.profile_task.start(ctx, move || {
            if settings.remote() {
                if let Ok((_, Some(specs))) = share::hello(&settings.ollama_url, &settings.remote_key) {
                    return Ok(hardware::evaluate(specs));
                }
            }
            Ok(hardware::detect())
        });
    }

    /// Find out whether the Mac's calendars may be used; with `ask`, show the
    /// system's permission question first.
    pub fn check_calendar_access(&self, ctx: &egui::Context, ask: bool) {
        if !crate::mac_calendar::available() {
            return;
        }
        self.mac_calendar_task.start(ctx, move || {
            let access = if ask { crate::mac_calendar::request_access() } else { crate::mac_calendar::access() };
            let (calendars, default) = if access == "granted" { crate::mac_calendar::writable_calendars().unwrap_or_default() } else { (Vec::new(), None) };
            Ok((access, calendars, default))
        });
    }

    /// Open the browser for a Microsoft or Google sign-in.
    pub fn start_sign_in(&mut self, ctx: &egui::Context, provider: crate::oauth::Provider, for_mail: bool) {
        self.signin_for_mail = for_mail;
        self.signin_cancel.store(false, Ordering::Relaxed);
        let cancel = self.signin_cancel.clone();
        self.signin.start(ctx, move || crate::oauth::sign_in(provider, &cancel).map(|who| (provider, who)));
    }

    /// Buttons to sign in with each provider. If a provider has not been
    /// set up yet, its button opens the setup steps right here.
    pub fn sign_in_buttons(&mut self, ui: &mut egui::Ui, for_mail: bool) {
        use crate::oauth::{self, Provider};
        if self.signin.running() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("Finish signing in in your browser…"));
                theme::small(ui, &self.palette, t("If the browser shows an error instead, press Cancel here."));
                if ui.small_button(t("Cancel")).clicked() {
                    self.signin_cancel.store(true, Ordering::Relaxed);
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            for provider in [Provider::Microsoft, Provider::Google] {
                if ui.button(tr!("Sign in with {}", provider.label())).clicked() {
                    if oauth::client(provider).is_some() {
                        self.signin_setup = None;
                        self.start_sign_in(ui.ctx(), provider, for_mail);
                    } else {
                        self.signin_setup = Some(provider);
                    }
                }
            }
        });
        if let Some(provider) = self.signin_setup {
            let p = self.palette;
            ui.add_space(4.0);
            egui::Frame::none().fill(p.code).rounding(14.0).inner_margin(16.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr!("One step before the first {} sign-in", provider.label())).size(16.0));
                theme::small(ui, &p, tr!("{} only lets apps it knows connect to mailboxes. MairiePilot has to be registered once — by you or your IT department, free, about ten minutes. Everyone in the company can then use the same identifier.", provider.label()));
                self.sign_in_setup(ui, provider);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, &p, &tr!("Sign in with {}", provider.label()), oauth::client(provider).is_some()).clicked() {
                        self.signin_setup = None;
                        self.start_sign_in(ui.ctx(), provider, for_mail);
                    }
                    if ui.button(t("Not now")).clicked() {
                        self.signin_setup = None;
                    }
                });
            });
        }
    }

    /// The steps to register the app with a provider, and the fields for the
    /// identifiers that registration gives.
    pub fn sign_in_setup(&mut self, ui: &mut egui::Ui, provider: crate::oauth::Provider) {
        use crate::oauth::Provider;
        let p = self.palette;
        let before = self.settings.clone();
        let (steps, page): (&[&str], &str) = match provider {
            Provider::Microsoft => (
                &[
                    "1. Open the registration page (button below) and sign in with a Microsoft account.",
                    "2. Name: MairiePilot. Supported account types: “Accounts in any organizational directory and personal Microsoft accounts”.",
                    "3. Redirect URI: choose “Public client/native (mobile & desktop)” and enter  http://localhost",
                    "4. Press Register, then copy the “Application (client) ID” shown on the overview page into the field below.",
                    "5. Under API permissions, add Microsoft Graph → Delegated: Mail.Read, Mail.Send, Calendars.ReadWrite, offline_access, User.Read.",
                ],
                "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/CreateApplicationBlade",
            ),
            Provider::Google => (
                &[
                    "1. Open the Google Cloud console (button below), create a project, and enable the Gmail API and the Google Calendar API.",
                    "2. Under “OAuth consent screen”, choose External, fill in the app name, and add the people who will use it as test users.",
                    "3. Under Credentials → Create credentials → OAuth client ID, choose application type “Desktop app”.",
                    "4. Copy the client ID and the client secret into the fields below.",
                ],
                "https://console.cloud.google.com/apis/credentials",
            ),
        };
        for step in steps {
            theme::small(ui, &p, *step);
        }
        if ui.button(t("Open the registration page")).clicked() {
            let _ = open::that(page);
        }
        match provider {
            Provider::Microsoft => {
                theme::field_label(ui, &p, "Microsoft application (client) id");
                ui.add(egui::TextEdit::singleline(&mut self.settings.microsoft_client_id).hint_text("00000000-0000-0000-0000-000000000000").desired_width(f32::INFINITY));
            }
            Provider::Google => {
                theme::field_label(ui, &p, "Google client id");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google_client_id).hint_text("….apps.googleusercontent.com").desired_width(f32::INFINITY));
                theme::field_label(ui, &p, "Google client secret");
                ui.add(egui::TextEdit::singleline(&mut self.settings.google_client_secret).password(true).desired_width(f32::INFINITY));
            }
        }
        if self.settings != before {
            self.save_settings();
        }
    }

    pub fn save_settings(&mut self) {
        store::save_settings(&self.settings);
    }

    /// Installed models that can hold a conversation.
    pub fn chat_models(&self) -> Vec<String> {
        self.runtime.models.iter().filter(|m| !m.is_helper()).map(|m| m.name.clone()).collect()
    }

    pub fn is_installed(&self, name: &str) -> bool {
        self.runtime.models.iter().any(|m| m.name == name)
    }

    /// A friendly name for a model: the persona's name, or the tidy model id.
    pub fn model_label(&self, name: &str) -> String {
        let bare = name.trim_end_matches(":latest");
        if let Some(persona) = self.personas.iter().find(|p| p.name == bare) {
            return format!("{} ({})", persona.display_name, if persona.trained { t("trained") } else { t("persona") });
        }
        // "hf.co/unsloth/Qwen3.5-9B-GGUF:UD-Q4_K_XL" is shown as "Qwen3.5-9B".
        match bare.strip_prefix("hf.co/") {
            Some(path) => {
                let repo = path.split('/').nth(1).unwrap_or(path).split(':').next().unwrap_or(path);
                let lower = repo.to_lowercase();
                let end = lower.rfind("-gguf").or_else(|| lower.rfind("_gguf")).unwrap_or(repo.len());
                repo[..end].to_string()
            }
            None => bare.to_string(),
        }
    }

    pub fn recompute_recommendation(&mut self) {
        self.recommendation = self.profile.as_ref().map(|p| catalog::recommend(p, &self.catalog, self.focus));
    }

    /// Start downloading a model; progress is shown wherever the model is listed.
    pub fn start_pull(&mut self, ctx: &egui::Context, name: String) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.pulls.lock().unwrap().insert(name.clone(), Pull { done: 0, total: 0, step: t("Starting…").into(), state: PullState::Downloading, cancel: cancel.clone() });
        let (pulls, changed, ctx) = (self.pulls.clone(), self.models_changed.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = ollama::pull(&name, &cancel, |done, total, step| {
                if let Some(pull) = pulls.lock().unwrap().get_mut(&name) {
                    pull.done = done;
                    pull.total = total;
                    pull.step = step.to_string();
                }
                ctx.request_repaint();
            });
            let mut pulls = pulls.lock().unwrap();
            match result {
                Err(error) if !cancel.load(Ordering::Relaxed) => {
                    if let Some(pull) = pulls.get_mut(&name) {
                        let lower = error.to_lowercase();
                        pull.state = PullState::Failed(if lower.contains("newer version") || lower.contains("unknown model architecture") || lower.contains("unsupported") {
                            tr!("Your Ollama version cannot run this model yet. Update Ollama, or pick another model. ({})", error)
                        } else {
                            error
                        });
                    }
                }
                _ => {
                    pulls.remove(&name);
                }
            }
            changed.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
    }

    pub fn new_chat(&mut self) {
        if let Some(live) = &self.live {
            live.cancel.store(true, Ordering::Relaxed);
        }
        self.live = None;
        self.chat = None;
        self.view = View::Chat;
        self.focus_input = true;
    }

    fn open_chat(&mut self, id: &str) {
        self.new_chat();
        self.chat = chat::load(id);
    }

    /// Pick up results of background work and keep derived state current.
    fn housekeeping(&mut self, ctx: &egui::Context) {
        if let Some(Ok(runtime)) = self.runtime_task.take() {
            self.runtime = runtime;
            // Make sure the default model is one that is actually installed.
            let models = self.chat_models();
            if !models.contains(&self.settings.default_model) {
                self.settings.default_model = models.first().cloned().unwrap_or_default();
                self.save_settings();
            }
            if self.runtime.checked && self.chat.is_none() && matches!(self.view, View::Chat | View::Home) && models.is_empty() {
                self.view = View::Pc; // first run: start with the PC check
            }
        }
        if self.starting_runtime.take().is_some() || self.models_changed.swap(false, Ordering::Relaxed) {
            self.personas = finetune::personas();
            self.refresh_runtime(ctx);
        }
        // Notice the runtime being started or stopped outside the app.
        if self.runtime_checked_at.elapsed() > Duration::from_secs(if self.runtime.running { 30 } else { 5 }) {
            self.runtime_checked_at = Instant::now();
            self.refresh_runtime(ctx);
        }
        if let Some(result) = self.signin.take() {
            match result {
                Ok((provider, who)) => {
                    // The town hall agenda stays the assistant's calendar until
                    // someone picks the outside one under Connections.
                    if self.signin_for_mail {
                        let account = crate::mail::Account { email: who.email.clone(), name: who.name.clone(), provider: Some(provider), ..Default::default() };
                        match crate::mail::save_account(&account, "") {
                            Ok(()) => {
                                crate::mail::save_inbox(&[]);
                                self.mail = MailState::new();
                            }
                            Err(error) => self.toast(error),
                        }
                    }
                    self.toast(tr!("Signed in as {}.", who.email));
                }
                Err(error) => self.toast(error),
            }
        }
        if let Some(Ok(state)) = self.mac_calendar_task.take() {
            self.mac_calendar = Some(state);
        }
        if let Some(Ok(profile)) = self.profile_task.take() {
            if !self.settings.remote() {
                share::set_specs(profile.specs.clone());
            }
            self.profile = Some(profile);
            self.recompute_recommendation();
            self.plan = None;
        }
        if let Some(result) = self.catalog_task.take() {
            match result {
                Ok(catalog) => {
                    self.toast(tr!("Catalog updated: {} models.", catalog.models.len()));
                    self.catalog = catalog;
                    self.recompute_recommendation();
                }
                Err(error) => self.toast(error),
            }
        }
        if !self.pulls.lock().unwrap().is_empty() || self.live.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        egui::SidePanel::left("sidebar")
            .exact_width(244.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(p.side).inner_margin(egui::Margin::symmetric(12.0, 14.0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                // The white mark on a green tile, the app's name and the town hall's.
                ui.horizontal(|ui| {
                    let (tile, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                    ui.painter().rect_filled(tile, 12.0, p.accent);
                    let size = self.logo.size_vec2();
                    let mark = egui::Rect::from_center_size(tile.center(), egui::vec2(24.0 * size.x / size.y, 24.0));
                    ui.painter().image(self.logo.id(), mark, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("MairiePilot").font(theme::bold(18.0)).color(p.ink));
                        if !self.settings.organisation_name.trim().is_empty() {
                            ui.label(RichText::new(self.settings.organisation_name.trim()).size(13.0).color(p.side_muted));
                        }
                    });
                });
                ui.add_space(12.0);

                use crate::ui::icons::Icon;
                let items = [
                    (View::Home, t("Home"), Icon::Home),
                    (View::Chat, t("Assistant"), Icon::Chat),
                    (View::Agenda, t("Agenda"), Icon::Calendar),
                    (View::Tools, t("Town hall tools"), Icon::Tools),
                    (View::Mail, t("Mail"), Icon::Mail),
                    (View::Knowledge, t("Documents & NAS"), Icon::Folder),
                ];
                let setup = [
                    (View::Pc, t("This PC & models"), Icon::Computer),
                    (View::Connections, t("Connections"), Icon::Link),
                    (View::Personas, t("Personas & training"), Icon::Person),
                    (View::Admin, t("Management"), Icon::People),
                    (View::Settings, t("Settings"), Icon::Gear),
                ];
                for (view, label, icon) in items {
                    if side_item(ui, &p, label, self.view == view, None, Some(icon)).0 {
                        if view == View::Chat && self.view != View::Chat {
                            self.focus_input = true;
                        }
                        self.view = view;
                    }
                }
                ui.add_space(8.0);
                egui::CollapsingHeader::new(RichText::new(t("Setup")).font(theme::bold(13.5)).color(p.side_muted)).id_salt("setup_menu").default_open(matches!(self.view, View::Pc | View::Connections | View::Personas | View::Admin | View::Settings)).show(ui, |ui| {
                    for (view, label, icon) in setup {
                        if view == View::Admin && !self.can_manage() {
                            continue;
                        }
                        if side_item(ui, &p, label, self.view == view, None, Some(icon)).0 {
                            self.view = view;
                        }
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t("Conversations")).font(theme::bold(13.5)).color(p.side_muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let new_chat = egui::Button::new(RichText::new(format!("+ {}", t("New"))).font(theme::bold(13.5)).color(p.accent)).fill(p.surface).stroke(egui::Stroke::new(1.0_f32, p.line)).rounding(8.0);
                        if ui.add(new_chat).on_hover_text(t("New conversation")).clicked() {
                            self.new_chat();
                        }
                    });
                });

                // The runtime indicator is pinned to the bottom; the list scrolls above it.
                egui::TopBottomPanel::bottom("runtime_status").frame(egui::Frame::none().inner_margin(egui::Margin { top: 8.0, ..Default::default() })).show_separator_line(false).show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
                        let colour = if !self.runtime.checked { p.side_muted } else if self.runtime.running { p.good } else { p.bad };
                        ui.painter().circle_filled(rect.center(), 4.0, colour);
                        let text = if !self.runtime.checked {
                            t("Checking the model runtime…").to_string()
                        } else if self.runtime.running {
                            if self.settings.remote() { tr!("{} · on {}", self.settings.account_name, self.settings.remote_name) } else { tr!("Runtime ready · Ollama {}", self.runtime.version) }
                        } else {
                            if self.settings.remote() { tr!("{} is not reachable", self.settings.remote_name) } else { t("Model runtime not running").to_string() }
                        };
                        ui.label(RichText::new(text).size(12.5).color(p.side_muted));
                    });
                });

                let current = self.chat.as_ref().map(|c| c.id.clone());
                let mut open = None;
                let mut delete = None;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for info in &self.chats {
                        let selected = current.as_deref() == Some(info.id.as_str());
                        let (clicked, removed) = side_item(ui, &p, &info.title, selected, Some(t("Delete conversation")), None);
                        if clicked {
                            open = Some(info.id.clone());
                        }
                        if removed {
                            delete = Some((info.id.clone(), info.title.clone()));
                        }
                    }
                });
                if let Some(id) = open {
                    self.open_chat(&id);
                }
                if let Some((id, title)) = delete {
                    self.confirm = Some(Confirm { question: tr!("Delete the conversation “{}”?", title), action: ConfirmAction::DeleteChat(id) });
                }
            });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        let p = self.palette;
        let mut decision = None;
        egui::Window::new(t("Please confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(18.0))
            .show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.label(&confirm.question);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, &p, t("Yes, go ahead"), true).clicked() {
                        decision = Some(true);
                    }
                    if ui.button(t("Cancel")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        let Some(approved) = decision else { return };
        let confirm = self.confirm.take().unwrap();
        if !approved {
            return;
        }
        match confirm.action {
            ConfirmAction::DeleteChat(id) => {
                chat::delete(&id);
                if self.chat.as_ref().is_some_and(|c| c.id == id) {
                    self.new_chat();
                }
                self.chats = chat::list();
            }
            ConfirmAction::DeleteModel(name) => {
                if let Err(error) = ollama::delete(&name) {
                    self.toast(error);
                }
                self.models_changed.store(true, Ordering::Relaxed);
            }
            ConfirmAction::RemoveFolder(id) => crate::knowledge::remove_source(&id),
            ConfirmAction::DeleteAccount(id) => self.admin.action.start(ctx, move || crate::org::admin_delete_user(id).map(|_| t("Account deleted.").to_string())),
            ConfirmAction::DeleteAgendaEntry(id) => self.agenda.remove.start(ctx, move || crate::agenda::delete(&id)),
            ConfirmAction::DeletePersona(name) => {
                if let Err(error) = finetune::delete_persona(&name) {
                    self.toast(error);
                }
                self.models_changed.store(true, Ordering::Relaxed);
            }
        }
    }

    fn toast_overlay(&mut self, ctx: &egui::Context) {
        let Some((text, since)) = &self.toast else { return };
        if since.elapsed() > Duration::from_secs(5) {
            self.toast = None;
            return;
        }
        let p = self.palette;
        egui::Area::new(egui::Id::new("toast")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::none().fill(p.ink).rounding(99.0).inner_margin(egui::Margin::symmetric(18.0, 9.0)).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new(text).color(p.paper));
            });
        });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// One row in the sidebar. Returns (clicked, delete clicked).
/// With an icon: a screen of the app (taller row, larger text) rather than a conversation.
fn side_item(ui: &mut egui::Ui, p: &Palette, label: &str, selected: bool, delete_hint: Option<&str>, icon: Option<crate::ui::icons::Icon>) -> (bool, bool) {
    let main = icon.is_some();
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, if main { 40.0 } else { 32.0 }), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered() || ui.rect_contains_pointer(rect);
    if selected {
        ui.painter().rect_filled(rect, 10.0, Color32::from_rgb(0xd3, 0xe6, 0xda));
    } else if hovered {
        ui.painter().rect_filled(rect, 10.0, p.side_hover);
    }
    let room = if delete_hint.is_some() && hovered { width - 40.0 } else { width - 20.0 };
    let colour = if selected { Color32::from_rgb(0x1d, 0x46, 0x33) } else { p.side_ink };
    let font = match (main, selected) {
        (true, true) => theme::bold(15.0),
        (true, false) => egui::FontId::proportional(15.0),
        (false, true) => theme::bold(14.0),
        (false, false) => egui::FontId::proportional(14.0),
    };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), font, colour);
    job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, ..Default::default() };
    let mut left = rect.left() + 10.0;
    if let Some(icon) = icon {
        let place = egui::Rect::from_center_size(egui::pos2(left + 10.0, rect.center().y), egui::vec2(20.0, 20.0));
        crate::ui::icons::draw(ui.painter(), place, icon, if selected { colour } else { p.side_muted });
        left += 30.0;
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(egui::pos2(left, rect.center().y - galley.size().y / 2.0), galley, colour);

    let mut removed = false;
    if let (Some(hint), true) = (delete_hint, hovered) {
        let x_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, rect.center().y), egui::vec2(22.0, 22.0));
        let x = ui.interact(x_rect, ui.id().with(("delete", label, rect.top() as i32)), egui::Sense::click()).on_hover_text(hint);
        ui.painter().text(x_rect.center(), egui::Align2::CENTER_CENTER, "×", egui::FontId::proportional(16.0), if x.hovered() { p.bad } else { p.side_muted });
        removed = x.clicked();
    }
    (response.clicked() && !removed, removed)
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // One light appearance, whatever the system's setting.
        if self.dark.is_none() {
            self.dark = Some(false);
            self.palette = Palette::of(false);
            theme::apply(ctx, &self.palette, false);
        }
        if let Some((offset, frames)) = self.start_scrolled {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("start_scrolled"), offset));
            self.start_scrolled = (frames < 120).then_some((offset, frames + 1));
            if self.start_scrolled.is_none() {
                ctx.data_mut(|d| d.remove::<f32>(egui::Id::new("start_scrolled")));
            }
            ctx.request_repaint();
        }
        self.housekeeping(ctx);
        self.sidebar(ctx);
        let fill = self.palette.paper;
        egui::CentralPanel::default().frame(egui::Frame::none().fill(fill)).show(ctx, |ui| match self.view {
            View::Home => self.home_view(ui),
            View::Agenda => self.agenda_view(ui),
            View::Tools => self.tools_view(ui),
            View::Chat => self.chat_view(ui),
            View::Mail => self.mail_view(ui),
            View::Admin if self.can_manage() => self.admin_view(ui),
            View::Admin => self.chat_view(ui),
            View::Pc => self.pc_view(ui),
            View::Knowledge => self.knowledge_view(ui),
            View::Connections => self.connections_view(ui),
            View::Personas => self.personas_view(ui),
            View::Settings => self.settings_view(ui),
        });
        self.confirm_dialog(ctx);
        self.toast_overlay(ctx);
    }
}
