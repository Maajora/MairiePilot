//! MairiePilot — a private AI assistant matched to your PC.
// On Windows, run as a windowed app without a console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agenda;
mod app;
mod calendar;
mod calendar_tools;
mod catalog;
mod chat;
mod clipboard;
mod cloud;
mod finetune;
mod hardware;
mod i18n;
mod i18n_fr;
mod knowledge;
mod mac_calendar;
mod mail;
mod oauth;
#[cfg(test)]
mod live_tests;
mod ollama;
mod openproject;
mod org;
mod share;
mod skills;
mod store;
mod ui;

use eframe::egui;

// macOS icons sit inside a margin; Windows and Linux icons run edge to edge.
#[cfg(target_os = "macos")]
const ICON: &[u8] = include_bytes!("../assets/brand/icon-macos.png");
#[cfg(not(target_os = "macos"))]
const ICON: &[u8] = include_bytes!("../assets/brand/icon.png");

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("MairiePilot")
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([860.0, 560.0])
            .with_icon(eframe::icon_data::from_png_bytes(ICON).expect("built-in icon is valid")),
        ..Default::default()
    };
    eframe::run_native("MairiePilot", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
