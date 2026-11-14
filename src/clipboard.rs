//! Reading the system clipboard for things a text box cannot paste:
//! a screenshot, a copied picture, or files copied in Finder / Explorer.
use image::{DynamicImage, RgbaImage};
use std::path::PathBuf;

pub enum Content {
    /// A picture, such as a screenshot.
    Picture(DynamicImage),
    /// Files copied in the file manager.
    Files(Vec<PathBuf>),
    Nothing,
}

/// A picture from raw RGBA pixels, as the clipboard hands them over.
pub fn from_rgba(width: usize, height: usize, pixels: Vec<u8>) -> Result<DynamicImage, String> {
    RgbaImage::from_raw(width as u32, height as u32, pixels).map(DynamicImage::ImageRgba8).ok_or_else(|| "The picture on the clipboard could not be read.".to_string())
}

/// What the clipboard holds, other than text. Copied files take precedence:
/// file managers put the file's icon on the clipboard next to it.
pub fn read() -> Result<Content, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| format!("The clipboard could not be opened: {e}"))?;
    if let Ok(files) = clipboard.get().file_list() {
        if !files.is_empty() {
            return Ok(Content::Files(files));
        }
    }
    match clipboard.get().image() {
        Ok(picture) => from_rgba(picture.width, picture.height, picture.bytes.into_owned()).map(Content::Picture),
        Err(_) => Ok(Content::Nothing),
    }
}

/// Whether a key press is the paste shortcut (and not a held-down repeat).
fn is_paste_key(event: &eframe::egui::Event) -> bool {
    use eframe::egui::{Event, Key};
    match event {
        Event::Key { key, pressed: true, repeat: false, modifiers, .. } => *key == Key::Paste || (*key == Key::V && modifiers.command) || (*key == Key::Insert && modifiers.shift),
        _ => false,
    }
}

/// True when these input events ask for a paste that carried no text (text is
/// delivered as a paste event and handled by the text box itself). The
/// request is removed from the events: egui may run a frame's input through
/// the screen more than once, and one key press must paste only once.
pub fn take_paste_request(events: &mut Vec<eframe::egui::Event>) -> bool {
    let asked = events.iter().any(is_paste_key);
    if asked {
        events.retain(|event| !is_paste_key(event));
    }
    asked
}

/// The paste shortcut, as written for this system.
pub fn shortcut() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+V" } else { "Ctrl+V" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Key, Modifiers};

    fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
    }

    #[test]
    fn pasted_pixels_become_a_picture_and_wrong_sizes_are_refused() {
        let picture = from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        assert_eq!((picture.width(), picture.height()), (2, 1));
        assert!(from_rgba(2, 2, vec![0; 7]).is_err());
    }

    #[test]
    fn only_a_real_paste_shortcut_asks_for_a_paste() {
        let command = Modifiers::COMMAND;
        let asks = |events: Vec<Event>| take_paste_request(&mut events.clone());
        assert!(asks(vec![key(Key::V, command, true)]));
        assert!(asks(vec![key(Key::Paste, Modifiers::NONE, true)]));
        assert!(asks(vec![key(Key::Insert, Modifiers::SHIFT, true)]));
        assert!(!asks(vec![key(Key::V, Modifiers::NONE, true)])); // typing the letter v
        assert!(!asks(vec![key(Key::V, command, false)])); // key released
        assert!(!asks(vec![Event::Key { key: Key::V, physical_key: None, pressed: true, repeat: true, modifiers: command }])); // held down
        assert!(!asks(vec![key(Key::C, command, true), Event::Text("v".into())]));
        assert!(!asks(vec![]));
    }

    #[test]
    fn one_key_press_pastes_once_even_if_the_same_events_are_seen_again() {
        let mut events = vec![key(Key::A, Modifiers::NONE, true), key(Key::V, Modifiers::COMMAND, true)];
        assert!(take_paste_request(&mut events));
        assert!(!take_paste_request(&mut events), "the same press was acted on twice");
        assert_eq!(events.len(), 1); // other events are left alone
    }
}
