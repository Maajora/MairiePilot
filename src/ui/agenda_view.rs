//! The agenda screen: a week or a day laid out like a wall planner, the
//! month beside it, and one colour per agenda (council, front desk, civil
//! registry, halls, technical services). The entries live in agenda.rs.
use super::theme;
use crate::agenda::{self, Entry, Occurrence, AGENDAS};
use crate::app::{App, Confirm, ConfirmAction, Slot};
use crate::i18n::{t, t_dyn};
use crate::tr;
use chrono::{Datelike, Duration, NaiveDate, Timelike};
use eframe::egui::{self, Align2, Color32, CursorIcon, Margin, Rect, RichText, Sense, Stroke};
use std::collections::HashSet;
use std::time::Instant;

const HOUR: f32 = 52.0;
const FIRST_HOUR: u32 = 7;
const LAST_HOUR: u32 = 21;
const GUTTER: f32 = 56.0;

pub struct AgendaUi {
    /// The day in view (day mode) or a day of the week in view.
    pub day: NaiveDate,
    pub week: bool,
    pub hidden: HashSet<String>,
    pub entries: Vec<Entry>,
    /// The days loaded, and when.
    loaded: Option<(NaiveDate, NaiveDate, Instant)>,
    load: Slot<Vec<Entry>>,
    pub load_error: Option<String>,
    save: Slot<Entry>,
    pub remove: Slot<Entry>,
    pub selected: Option<(String, NaiveDate)>,
    pub editor: Option<Entry>,
    pub error: String,
    pub ask: String,
    /// Set once the planner has been scrolled to the morning.
    scrolled: bool,
}

impl AgendaUi {
    pub fn new() -> Self {
        Self {
            day: today(),
            week: true,
            hidden: HashSet::new(),
            entries: Vec::new(),
            loaded: None,
            load: Slot::new(),
            load_error: None,
            save: Slot::new(),
            remove: Slot::new(),
            selected: None,
            editor: None,
            error: String::new(),
            ask: String::new(),
            scrolled: false,
        }
    }

    fn range(&self) -> (NaiveDate, NaiveDate) {
        let monday = agenda::week_start(self.day);
        (monday, monday + Duration::days(6))
    }

    /// Ask for the entries again: after a change, or to see colleagues' changes.
    pub fn reload(&mut self) {
        self.loaded = None;
    }
}

pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn colours(id: &str) -> (Color32, Color32, Color32) {
    let (_, _, fill, bar, text) = agenda::agenda(id);
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    (rgb(fill), rgb(bar), rgb(text))
}

pub fn agenda_name(id: &str) -> String {
    t_dyn(agenda::agenda(id).1).into_owned()
}

pub fn weekday_short(day: NaiveDate) -> &'static str {
    [t("Mon"), t("Tue"), t("Wed"), t("Thu"), t("Fri"), t("Sat"), t("Sun")][day.weekday().num_days_from_monday() as usize]
}

pub fn weekday_long(day: NaiveDate) -> &'static str {
    [t("Monday"), t("Tuesday"), t("Wednesday"), t("Thursday"), t("Friday"), t("Saturday"), t("Sunday")][day.weekday().num_days_from_monday() as usize]
}

pub fn month_name(month: u32) -> &'static str {
    [t("January"), t("February"), t("March"), t("April"), t("May"), t("June"), t("July"), t("August"), t("September"), t("October"), t("November"), t("December")][(month as usize + 11) % 12]
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// "Thursday 26 November 2026"
pub fn long_date(day: NaiveDate) -> String {
    capitalised(&format!("{} {} {} {}", weekday_long(day), day.day(), month_name(day.month()), day.year()))
}

/// "09:30" is shown as "9:30"; "9 h 30" in French.
pub fn clock(text: &str) -> String {
    match agenda::parse_time(text) {
        Some(time) if crate::i18n::current() == crate::i18n::Language::French => {
            if time.minute() == 0 { format!("{} h", time.hour()) } else { format!("{} h {:02}", time.hour(), time.minute()) }
        }
        Some(time) => format!("{}:{:02}", time.hour(), time.minute()),
        None => String::new(),
    }
}

pub fn times(entry: &Entry) -> String {
    if entry.start.is_empty() {
        return t("All day").to_string();
    }
    if entry.end.is_empty() { clock(&entry.start) } else { format!("{} – {}", clock(&entry.start), clock(&entry.end)) }
}

/// Side-by-side places for entries that overlap on one day: (index, count).
fn columns(items: &[(u32, u32)]) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| (items[i].0, std::cmp::Reverse(items[i].1)));
    let mut place = vec![(0usize, 1usize); items.len()];
    let mut group: Vec<usize> = Vec::new();
    let mut group_end = 0u32;
    let mut column_ends: Vec<u32> = Vec::new();
    let close = |group: &mut Vec<usize>, column_ends: &mut Vec<u32>, place: &mut Vec<(usize, usize)>| {
        for &i in group.iter() {
            place[i].1 = column_ends.len().max(1);
        }
        group.clear();
        column_ends.clear();
    };
    for &i in &order {
        let (start, end) = items[i];
        if !group.is_empty() && start >= group_end {
            close(&mut group, &mut column_ends, &mut place);
        }
        let column = column_ends.iter().position(|&e| e <= start).unwrap_or(column_ends.len());
        if column == column_ends.len() {
            column_ends.push(end);
        } else {
            column_ends[column] = end;
        }
        place[i].0 = column;
        group.push(i);
        group_end = if group.len() == 1 { end } else { group_end.max(end) };
    }
    close(&mut group, &mut column_ends, &mut place);
    place
}

impl App {
    /// Load the week in view when needed, and pick up finished work.
    pub fn agenda_housekeeping(&mut self, ctx: &egui::Context) {
        let wanted = self.agenda.range();
        let stale = match self.agenda.loaded {
            Some((from, to, at)) => (from, to) != wanted || at.elapsed().as_secs() > 30,
            None => true,
        };
        if stale && !self.agenda.load.running() {
            let (from, to) = wanted;
            self.agenda.loaded = Some((from, to, Instant::now()));
            self.agenda.load.start(ctx, move || agenda::list(from, to));
        }
        if let Some(result) = self.agenda.load.take() {
            match result {
                Ok(entries) => {
                    self.agenda.entries = entries;
                    self.agenda.load_error = None;
                }
                Err(error) => self.agenda.load_error = Some(error),
            }
        }
        if let Some(result) = self.agenda.save.take() {
            match result {
                Ok(saved) => {
                    let day = agenda::parse_date(&saved.date).unwrap_or(self.agenda.day);
                    self.agenda.selected = Some((saved.id.clone(), day));
                    self.agenda.editor = None;
                    self.agenda.error.clear();
                    self.agenda.day = day;
                    self.agenda.reload();
                    self.home.reload();
                    self.toast(t("Saved in the agenda."));
                }
                Err(error) => self.agenda.error = t_dyn(&error).into_owned(),
            }
        }
        if let Some(result) = self.agenda.remove.take() {
            match result {
                Ok(_) => {
                    self.agenda.selected = None;
                    self.agenda.reload();
                    self.home.reload();
                    self.toast(t("Removed from the agenda."));
                }
                Err(error) => self.toast(error),
            }
        }
    }

    /// Open the form for a new entry.
    pub fn new_agenda_entry(&mut self, day: NaiveDate, start_minutes: Option<u32>) {
        let agenda = AGENDAS.iter().map(|a| a.0).find(|id| !self.agenda.hidden.contains(*id)).unwrap_or("desk");
        let (start, end) = match start_minutes {
            Some(m) => (format!("{:02}:{:02}", m / 60, m % 60), format!("{:02}:{:02}", (m + 60).min(23 * 60 + 59) / 60, (m + 60).min(23 * 60 + 59) % 60)),
            None => ("09:00".into(), "10:00".into()),
        };
        self.agenda.editor = Some(Entry { date: day.format("%Y-%m-%d").to_string(), start, end, agenda: agenda.into(), ..Default::default() });
        self.agenda.error.clear();
    }

    pub fn agenda_view(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        self.agenda_housekeeping(ui.ctx());

        // ---- left: new entry, the month, the agendas
        egui::SidePanel::left("agenda_side").exact_width(244.0).resizable(false).show_separator_line(false).frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 20.0, right: 8.0, top: 20.0, bottom: 16.0 })).show_inside(ui, |ui| {
            let button = egui::Button::new(RichText::new(format!("+  {}", t("New event"))).font(theme::bold(15.0)).color(p.accent_ink)).fill(p.accent).stroke(Stroke::NONE).rounding(12.0);
            if ui.add_sized([ui.available_width(), 42.0], button).clicked() {
                let day = self.agenda.day;
                self.new_agenda_entry(day, None);
                self.agenda.selected = None;
            }
            ui.add_space(14.0);
            self.mini_month(ui);
            ui.add_space(14.0);
            ui.label(RichText::new(t("Town hall agendas")).font(theme::bold(14.5)).color(p.ink));
            ui.add_space(2.0);
            for (id, _, _, _, _) in AGENDAS {
                let (_, bar, _) = colours(id);
                let mut shown = !self.agenda.hidden.contains(id);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(rect, 3.0, bar);
                    if ui.checkbox(&mut shown, agenda_name(id)).changed() {
                        if shown { self.agenda.hidden.remove(id); } else { self.agenda.hidden.insert(id.to_string()); }
                    }
                });
            }
            ui.add_space(12.0);
            let where_kept = if self.settings.remote() { tr!("Shared with the team, kept on {}.", self.settings.remote_name) } else if self.settings.share_enabled { t("Shared with the team, kept on this computer.").to_string() } else { t("Kept on this computer.").to_string() };
            theme::small(ui, &p, where_kept);
        });

        // ---- right: the entry chosen, or the form
        if self.agenda.editor.is_some() || self.agenda.selected.is_some() {
            egui::SidePanel::right("agenda_detail").exact_width(330.0).resizable(false).show_separator_line(false).frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 8.0, right: 20.0, top: 20.0, bottom: 16.0 })).show_inside(ui, |ui| {
                egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).rounding(18.0).inner_margin(20.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        if self.agenda.editor.is_some() { self.agenda_editor(ui) } else { self.agenda_detail(ui) }
                    });
                });
            });
        }

        // ---- the planner
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.paper).inner_margin(Margin { left: 12.0, right: 12.0, top: 18.0, bottom: 14.0 })).show_inside(ui, |ui| {
            self.agenda_toolbar(ui);
            ui.add_space(8.0);
            if let Some(error) = &self.agenda.load_error {
                ui.label(RichText::new(tr!("The agenda could not be read: {}", t_dyn(error))).color(p.bad));
            }
            egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).rounding(18.0).inner_margin(Margin { left: 0.0, right: 8.0, top: 6.0, bottom: 6.0 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height());
                self.planner(ui);
            });
        });
    }

    fn agenda_toolbar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(t("Agenda")).font(theme::bold(26.0)).color(p.ink));
            ui.add_space(8.0);
            if ui.button(t("Today")).clicked() {
                self.agenda.day = today();
            }
            let step = if self.agenda.week { 7 } else { 1 };
            if ui.button("‹").on_hover_text(t("Previous")).clicked() {
                self.agenda.day -= Duration::days(step);
            }
            if ui.button("›").on_hover_text(t("Next")).clicked() {
                self.agenda.day += Duration::days(step);
            }
            let label = if self.agenda.week {
                let (from, to) = self.agenda.range();
                if from.month() == to.month() {
                    format!("{} – {} {} {}", from.day(), to.day(), month_name(to.month()), to.year())
                } else {
                    format!("{} {} – {} {} {}", from.day(), month_name(from.month()), to.day(), month_name(to.month()), to.year())
                }
            } else {
                long_date(self.agenda.day)
            };
            ui.label(RichText::new(label).font(theme::bold(18.0)).color(p.ink));
            if self.agenda.load.running() {
                ui.spinner();
            }
            ui.add_space(12.0);
            for (week, label) in [(false, t("Day")), (true, t("Week"))] {
                let on = self.agenda.week == week;
                let button = egui::Button::new(RichText::new(label).font(if on { theme::bold(15.0) } else { egui::FontId::proportional(15.0) }).color(if on { p.accent_ink } else { p.ink })).fill(if on { p.accent } else { p.surface }).rounding(10.0);
                if ui.add(button).clicked() {
                    self.agenda.week = week;
                }
            }
        });
        ui.add_space(6.0);
        // Ask the assistant to plan something in words.
        egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).rounding(14.0).inner_margin(Margin::symmetric(14.0, 6.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t("Plan with the assistant")).font(theme::bold(15.0)).color(p.accent));
                let id = egui::Id::new("agenda_ask");
                let enter = ui.memory(|m| m.has_focus(id)) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let field = egui::TextEdit::singleline(&mut self.agenda.ask).id(id).frame(false).hint_text(t("“Find an hour for the finance committee next week”")).desired_width(ui.available_width() - 110.0);
                ui.add(field);
                let ready = !self.agenda.ask.trim().is_empty();
                if (theme::primary(ui, &p, t("Ask"), ready).clicked() || enter) && ready {
                    let text = std::mem::take(&mut self.agenda.ask);
                    self.ask_assistant(ui.ctx(), text);
                }
            });
        });
    }

    fn mini_month(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let first = NaiveDate::from_ymd_opt(self.agenda.day.year(), self.agenda.day.month(), 1).unwrap_or(self.agenda.day);
        egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).rounding(14.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(capitalised(&format!("{} {}", month_name(first.month()), first.year()))).font(theme::bold(14.5)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("›").on_hover_text(t("Next month")).clicked() {
                        self.agenda.day = first.checked_add_months(chrono::Months::new(1)).unwrap_or(first);
                    }
                    if ui.small_button("‹").on_hover_text(t("Previous month")).clicked() {
                        self.agenda.day = first.checked_sub_months(chrono::Months::new(1)).unwrap_or(first);
                    }
                });
            });
            let width = ui.available_width();
            let cell = (width / 7.0).floor();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, cell * 7.0), Sense::hover());
            let painter = ui.painter_at(rect);
            for (i, name) in [t("Mon"), t("Tue"), t("Wed"), t("Thu"), t("Fri"), t("Sat"), t("Sun")].iter().enumerate() {
                let centre = egui::pos2(rect.left() + cell * (i as f32 + 0.5), rect.top() + cell * 0.5);
                painter.text(centre, Align2::CENTER_CENTER, name.chars().next().unwrap_or(' ').to_string(), egui::FontId::proportional(12.0), p.muted);
            }
            let start = agenda::week_start(first);
            let (week_from, week_to) = self.agenda.range();
            for index in 0..42 {
                let day = start + Duration::days(index);
                let (row, column) = (index / 7, index % 7);
                let cell_rect = Rect::from_min_size(egui::pos2(rect.left() + cell * column as f32, rect.top() + cell * (row as f32 + 1.0)), egui::vec2(cell, cell));
                let response = ui.interact(cell_rect, egui::Id::new(("mini_month", day)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let in_month = day.month() == first.month();
                let chosen = if self.agenda.week { day >= week_from && day <= week_to } else { day == self.agenda.day };
                if chosen {
                    painter.rect_filled(cell_rect.shrink(1.0), 7.0, p.accent_soft);
                } else if response.hovered() {
                    painter.rect_filled(cell_rect.shrink(1.0), 7.0, p.code);
                }
                let is_today = day == today();
                if is_today {
                    painter.circle_filled(cell_rect.center(), cell * 0.42, p.accent);
                }
                let colour = if is_today { p.accent_ink } else if in_month { p.ink } else { p.faint.gamma_multiply(0.7) };
                painter.text(cell_rect.center(), Align2::CENTER_CENTER, day.day().to_string(), if is_today { theme::bold(12.5) } else { egui::FontId::proportional(12.5) }, colour);
                if response.clicked() {
                    self.agenda.day = day;
                }
            }
        });
    }

    fn planner(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let days: Vec<NaiveDate> = if self.agenda.week { let (from, _) = self.agenda.range(); (0..7).map(|i| from + Duration::days(i)).collect() } else { vec![self.agenda.day] };
        let visible: Vec<Occurrence> = agenda::occurrences(&self.agenda.entries, days[0], *days.last().unwrap()).into_iter().filter(|o| !self.agenda.hidden.contains(&o.entry.agenda)).collect();
        let width = ui.available_width();
        let column = ((width - GUTTER) / days.len() as f32).max(40.0);
        let mut select: Option<(String, NaiveDate)> = None;
        let mut new_at: Option<(NaiveDate, Option<u32>)> = None;

        // ---- day names, and all-day entries under them
        let all_day: Vec<&Occurrence> = visible.iter().filter(|o| o.entry.start.is_empty()).collect();
        let rows = days.iter().map(|d| all_day.iter().filter(|o| o.day == *d).count()).max().unwrap_or(0);
        let head_height = 58.0 + rows as f32 * 24.0;
        let (head, _) = ui.allocate_exact_size(egui::vec2(width, head_height), Sense::hover());
        for (i, day) in days.iter().enumerate() {
            let x = head.left() + GUTTER + column * i as f32;
            let cell = Rect::from_min_size(egui::pos2(x, head.top()), egui::vec2(column, 56.0));
            let response = ui.interact(cell, egui::Id::new(("day_head", *day)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(t("Show this day"));
            if response.clicked() {
                self.agenda.day = *day;
                self.agenda.week = false;
            }
            let is_today = *day == today();
            let painter = ui.painter();
            painter.text(egui::pos2(cell.center().x, cell.top() + 12.0), Align2::CENTER_CENTER, weekday_short(*day).to_uppercase(), theme::bold(11.5), if is_today { p.accent } else { p.muted });
            let number = egui::pos2(cell.center().x, cell.top() + 36.0);
            if is_today {
                painter.circle_filled(number, 17.0, p.accent);
            } else if response.hovered() {
                painter.circle_filled(number, 17.0, p.code);
            }
            painter.text(number, Align2::CENTER_CENTER, day.day().to_string(), egui::FontId::proportional(20.0), if is_today { p.accent_ink } else { p.ink });
            for (row, occurrence) in all_day.iter().filter(|o| o.day == *day).enumerate() {
                let chip = Rect::from_min_size(egui::pos2(x + 3.0, head.top() + 58.0 + row as f32 * 24.0), egui::vec2(column - 6.0, 21.0));
                if self.event_box(ui, chip, occurrence, false) {
                    select = Some((occurrence.entry.id.clone(), occurrence.day));
                }
            }
        }
        ui.painter().hline(head.left()..=head.right(), head.bottom(), Stroke::new(1.0_f32, p.line));

        // ---- the hours
        let mut area = egui::ScrollArea::vertical().id_salt("planner").auto_shrink([false, false]);
        if !self.agenda.scrolled {
            // Open on the working day: 8 o'clock at the top.
            area = area.vertical_scroll_offset(HOUR * (8 - FIRST_HOUR) as f32);
            self.agenda.scrolled = true;
        }
        area.show(ui, |ui| {
            let height = HOUR * (LAST_HOUR - FIRST_HOUR) as f32 + 12.0;
            let (rect, grid) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
            let top = rect.top() + 6.0;
            let painter = ui.painter_at(rect);
            for (i, day) in days.iter().enumerate() {
                let x = rect.left() + GUTTER + column * i as f32;
                if day.weekday().num_days_from_monday() >= 5 {
                    painter.rect_filled(Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + column, rect.bottom())), 0.0, Color32::from_rgb(0xfa, 0xfa, 0xf7));
                }
                painter.vline(x, rect.top()..=rect.bottom(), Stroke::new(1.0_f32, p.code));
            }
            for hour in FIRST_HOUR..=LAST_HOUR {
                let y = top + HOUR * (hour - FIRST_HOUR) as f32;
                painter.hline((rect.left() + GUTTER)..=rect.right(), y, Stroke::new(1.0_f32, p.code));
                if hour < LAST_HOUR {
                    let label = if crate::i18n::current() == crate::i18n::Language::French { format!("{hour} h") } else { format!("{hour}:00") };
                    painter.text(egui::pos2(rect.left() + GUTTER - 10.0, y), Align2::RIGHT_CENTER, label, egui::FontId::proportional(12.0), p.muted);
                }
            }
            let y_of = |minutes: u32| top + (minutes as f32 / 60.0 - FIRST_HOUR as f32) * HOUR;

            for (i, day) in days.iter().enumerate() {
                let x = rect.left() + GUTTER + column * i as f32;
                let timed: Vec<&Occurrence> = visible.iter().filter(|o| o.day == *day && !o.entry.start.is_empty()).collect();
                let spans: Vec<(u32, u32)> = timed.iter().map(|o| o.entry.minutes().unwrap_or((9 * 60, 10 * 60))).collect();
                for ((occurrence, (start, end)), (index, count)) in timed.iter().zip(&spans).zip(columns(&spans)) {
                    let (start, end) = ((*start).clamp(FIRST_HOUR * 60, LAST_HOUR * 60 - 15), (*end).clamp(FIRST_HOUR * 60 + 15, LAST_HOUR * 60));
                    let slot = (column - 8.0) / count as f32;
                    let area = Rect::from_min_max(egui::pos2(x + 4.0 + slot * index as f32, y_of(start) + 1.0), egui::pos2(x + 4.0 + slot * (index + 1) as f32 - 2.0, y_of(end) - 2.0));
                    if self.event_box(ui, area, occurrence, true) {
                        select = Some((occurrence.entry.id.clone(), occurrence.day));
                    }
                }
                // Where the day stands now.
                if *day == today() {
                    let now = chrono::Local::now().time();
                    let minutes = now.hour() * 60 + now.minute();
                    if (FIRST_HOUR * 60..LAST_HOUR * 60).contains(&minutes) {
                        let y = y_of(minutes);
                        let orange = Color32::from_rgb(0xd9, 0x82, 0x2b);
                        ui.painter().hline(x..=(x + column), y, Stroke::new(2.0_f32, orange));
                        ui.painter().circle_filled(egui::pos2(x, y), 4.5, orange);
                    }
                }
            }
            // A click on an empty slot starts a new entry at that time.
            if select.is_none() && grid.clicked() {
                if let Some(pos) = grid.interact_pointer_pos() {
                    let index = ((pos.x - rect.left() - GUTTER) / column).floor();
                    if index >= 0.0 && (index as usize) < days.len() {
                        let minutes = ((pos.y - top) / HOUR * 60.0).max(0.0) as u32 + FIRST_HOUR * 60;
                        new_at = Some((days[index as usize], Some(minutes / 30 * 30)));
                    }
                }
            }
            if grid.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Cell);
            }
        });

        if let Some(choice) = select {
            self.agenda.selected = Some(choice);
            self.agenda.editor = None;
        }
        if let Some((day, minutes)) = new_at {
            self.agenda.selected = None;
            self.new_agenda_entry(day, minutes);
        }
    }

    /// One entry on the planner; true when clicked.
    fn event_box(&self, ui: &mut egui::Ui, area: Rect, occurrence: &Occurrence, timed: bool) -> bool {
        let p = self.palette;
        let (fill, bar, ink) = colours(&occurrence.entry.agenda);
        let chosen = self.agenda.selected.as_ref().is_some_and(|(id, day)| *id == occurrence.entry.id && *day == occurrence.day);
        let response = ui.interact(area, egui::Id::new(("entry", &occurrence.entry.id, occurrence.day)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter().with_clip_rect(area.expand(2.0));
        if chosen {
            painter.rect_filled(area.translate(egui::vec2(0.0, 3.0)).expand(1.0), 9.0, Color32::from_black_alpha(18));
        }
        painter.rect_filled(area, 8.0, fill);
        if chosen || response.hovered() {
            painter.rect_stroke(area, 8.0, Stroke::new(if chosen { 2.0_f32 } else { 1.0_f32 }, bar));
        }
        let inner = area.shrink2(egui::vec2(7.0, 3.0));
        let painter = ui.painter().with_clip_rect(inner);
        // Text that does not fit ends in "…" rather than breaking words apart.
        let line = |text: String, font: egui::FontId, rows: usize| {
            let mut job = egui::text::LayoutJob::simple(text, font, ink, inner.width());
            job.wrap = egui::text::TextWrapping { max_width: inner.width(), max_rows: rows.max(1), break_anywhere: false, overflow_character: Some('…') };
            ui.fonts(|f| f.layout_job(job))
        };
        let narrow = inner.width() < 90.0;
        let room = ((inner.height() - if timed { 16.0 } else { 0.0 }) / 17.0).floor().max(1.0) as usize;
        let galley = line(occurrence.entry.title.clone(), theme::bold(13.0), if narrow { 1.min(room) } else { room.min(3) });
        let mut y = inner.top() + galley.size().y;
        painter.galley(inner.min, galley, ink);
        if timed && inner.bottom() - y >= 13.0 {
            let galley = line(times(&occurrence.entry), egui::FontId::proportional(12.0), 1);
            painter.galley(egui::pos2(inner.left(), y), galley, ink);
            y += 16.0;
            if inner.bottom() - y >= 13.0 && !occurrence.entry.location.is_empty() {
                painter.galley(egui::pos2(inner.left(), y), line(occurrence.entry.location.clone(), egui::FontId::proportional(12.0), 1), ink);
            }
        }
        let response = response.on_hover_ui(|ui| {
            ui.label(RichText::new(&occurrence.entry.title).font(theme::bold(14.0)));
            ui.label(format!("{} · {}", long_date(occurrence.day), times(&occurrence.entry)));
            if !occurrence.entry.location.is_empty() {
                ui.label(RichText::new(&occurrence.entry.location).color(p.muted));
            }
        });
        response.clicked()
    }

    fn agenda_detail(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let Some((id, day)) = self.agenda.selected.clone() else { return };
        let Some(entry) = self.agenda.entries.iter().find(|e| e.id == id).cloned() else {
            theme::muted(ui, &p, t("This entry is no longer in the agenda."));
            if ui.button(t("Close")).clicked() {
                self.agenda.selected = None;
            }
            return;
        };
        let (fill, _, ink) = colours(&entry.agenda);
        ui.horizontal(|ui| {
            egui::Frame::none().fill(fill).rounding(99.0).inner_margin(Margin::symmetric(10.0, 3.0)).show(ui, |ui| {
                ui.label(RichText::new(agenda_name(&entry.agenda)).font(theme::bold(13.0)).color(ink));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text(t("Close")).clicked() {
                    self.agenda.selected = None;
                }
            });
        });
        ui.add_space(6.0);
        ui.label(RichText::new(&entry.title).font(theme::bold(21.0)).color(p.ink));
        ui.add_space(6.0);
        let mut when = format!("{} · {}", long_date(day), times(&entry));
        if entry.weekly {
            when = format!("{when}\n{}", t("Every week"));
        }
        ui.label(when);
        if !entry.location.is_empty() {
            ui.label(RichText::new(tr!("Place: {}", entry.location)).color(p.ink));
        }
        if !entry.notes.is_empty() {
            ui.add_space(4.0);
            egui::Frame::none().fill(p.paper).rounding(12.0).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(&entry.notes);
            });
        }
        if !entry.author.is_empty() {
            theme::small(ui, &p, tr!("Added by {}", entry.author));
        }
        ui.add_space(10.0);
        let full = ui.available_width();
        if ui.add_sized([full, 40.0], egui::Button::new(RichText::new(t("Ask the assistant about it")).font(theme::bold(15.0)).color(p.accent_ink)).fill(p.accent).rounding(10.0)).clicked() {
            let place = if entry.location.is_empty() { String::new() } else { format!(", {}", entry.location) };
            self.new_chat();
            self.input = tr!("About “{}” ({}, {}{}): ", entry.title, long_date(day), times(&entry), place);
            self.focus_input = true;
        }
        ui.horizontal(|ui| {
            let half = (full - 8.0) / 2.0;
            if ui.add_sized([half, 38.0], egui::Button::new(t("Edit"))).clicked() {
                self.agenda.editor = Some(entry.clone());
                self.agenda.error.clear();
            }
            if ui.add_sized([half, 38.0], egui::Button::new(RichText::new(t("Delete")).color(p.bad))).clicked() {
                self.confirm = Some(Confirm { question: tr!("Remove “{}” from the agenda?", entry.title), action: ConfirmAction::DeleteAgendaEntry(entry.id.clone()) });
            }
        });
    }

    fn agenda_editor(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        let Some(entry) = self.agenda.editor.as_mut() else { return };
        let is_new = entry.id.is_empty();
        ui.label(RichText::new(if is_new { t("New event") } else { t("Edit event") }).font(theme::bold(20.0)).color(p.ink));
        ui.add_space(4.0);
        let full = ui.available_width();
        theme::field_label(ui, &p, t("Title"));
        ui.add(egui::TextEdit::singleline(&mut entry.title).hint_text(t("e.g. Finance committee")).desired_width(full));
        theme::field_label(ui, &p, t("Agenda"));
        egui::ComboBox::from_id_salt("entry_agenda").width(full - 8.0).selected_text(agenda_name(&entry.agenda)).show_ui(ui, |ui| {
            for (id, _, _, _, _) in AGENDAS {
                ui.selectable_value(&mut entry.agenda, id.to_string(), agenda_name(id));
            }
        });
        theme::field_label(ui, &p, t("Day"));
        ui.horizontal(|ui| {
            if ui.small_button("‹").clicked() {
                if let Some(d) = agenda::parse_date(&entry.date) { entry.date = (d - Duration::days(1)).format("%Y-%m-%d").to_string(); }
            }
            ui.add(egui::TextEdit::singleline(&mut entry.date).hint_text("2026-11-26").desired_width(100.0));
            if ui.small_button("›").clicked() {
                if let Some(d) = agenda::parse_date(&entry.date) { entry.date = (d + Duration::days(1)).format("%Y-%m-%d").to_string(); }
            }
        });
        if let Some(day) = agenda::parse_date(&entry.date) {
            theme::small(ui, &p, long_date(day));
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                theme::field_label(ui, &p, t("Start"));
                ui.add(egui::TextEdit::singleline(&mut entry.start).hint_text("09:00").desired_width(90.0));
            });
            ui.vertical(|ui| {
                theme::field_label(ui, &p, t("End"));
                ui.add(egui::TextEdit::singleline(&mut entry.end).hint_text("10:00").desired_width(90.0));
            });
        });
        theme::small(ui, &p, t("Leave both times empty for an all-day event."));
        theme::field_label(ui, &p, t("Place"));
        ui.add(egui::TextEdit::singleline(&mut entry.location).hint_text(t("e.g. Council room")).desired_width(full));
        theme::field_label(ui, &p, t("Notes"));
        ui.add(egui::TextEdit::multiline(&mut entry.notes).desired_rows(3).desired_width(full));
        ui.checkbox(&mut entry.weekly, t("Every week"));
        if !self.agenda.error.is_empty() {
            ui.label(RichText::new(&self.agenda.error).color(p.bad));
        }
        ui.add_space(8.0);
        let mut cancel = false;
        let saving = self.agenda.save.running();
        ui.horizontal(|ui| {
            if theme::primary(ui, &p, if is_new { t("Add to the agenda") } else { t("Save") }, !saving).clicked() {
                match entry.problem() {
                    Some(problem) => self.agenda.error = t_dyn(problem).into_owned(),
                    None => {
                        let entry = entry.clone();
                        self.agenda.save.start(&ctx, move || agenda::save(&entry));
                    }
                }
            }
            if ui.button(t("Cancel")).clicked() {
                cancel = true;
            }
            if saving {
                ui.spinner();
            }
        });
        if cancel {
            self.agenda.editor = None;
            self.agenda.error.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_entries_sit_side_by_side_and_others_take_the_full_width() {
        // 9–10 and 9:30–11 overlap; 11–12 is alone.
        let places = columns(&[(540, 600), (570, 660), (660, 720)]);
        assert_eq!(places, vec![(0, 2), (1, 2), (0, 1)]);
        // A third entry fitting under the first reuses its column.
        let places = columns(&[(540, 600), (570, 700), (600, 650)]);
        assert_eq!(places, vec![(0, 2), (1, 2), (0, 2)]);
        assert!(columns(&[]).is_empty());
    }

    #[test]
    fn dates_and_times_read_naturally() {
        crate::i18n::set(crate::i18n::Language::English);
        let day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        assert_eq!(long_date(day), "Thursday 26 November 2026");
        assert_eq!(clock("09:30"), "9:30");
        let entry = Entry { start: "14:00".into(), end: "16:00".into(), ..Default::default() };
        assert_eq!(times(&entry), "14:00 – 16:00");
    }
}
