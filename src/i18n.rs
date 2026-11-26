//! Interface languages. English text is written in the code as usual and
//! doubles as the key; other languages are tables from that English text to
//! its translation (see i18n_fr.rs). Anything without a translation is shown
//! in English, and a test lists what is missing.
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Language {
    English,
    French,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::French];

    /// The language's own name, as shown in the language list.
    pub fn name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::French => "Français",
        }
    }

    /// The code stored in settings.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::French => "fr",
        }
    }

    pub fn from_code(code: &str) -> Language {
        if code == "fr" { Language::French } else { Language::English }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);
static FRENCH: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| crate::i18n_fr::TEXT.iter().copied().collect());

pub fn set(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn current() -> Language {
    if CURRENT.load(Ordering::Relaxed) == Language::French as u8 { Language::French } else { Language::English }
}

/// Text written in the code, in the current language.
pub fn t(text: &'static str) -> &'static str {
    match current() {
        Language::English => text,
        Language::French => FRENCH.get(text).copied().unwrap_or(text),
    }
}

/// Text that arrives at run time (a message from another part of the app,
/// a label passed through a helper): translated when it is a known phrase.
pub fn t_dyn(text: &str) -> Cow<'_, str> {
    match current() {
        Language::English => Cow::Borrowed(text),
        Language::French => FRENCH.get(text).map(|fr| Cow::Borrowed(*fr)).unwrap_or(Cow::Borrowed(text)),
    }
}

/// Put values into a template: "{}" takes the next value, "{1}" the second
/// one — so a translation can use the values in a different order.
pub fn fill(template: &str, values: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else { break };
        let inside = &rest[open + 1..open + close];
        let index = if inside.is_empty() {
            next += 1;
            Some(next - 1)
        } else {
            inside.parse::<usize>().ok()
        };
        match index.and_then(|i| values.get(i)) {
            Some(value) => out.push_str(&value.to_string()),
            None => out.push_str(&rest[open..open + close + 1]),
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

/// Like `format!`, but the text is translated first. Only plain "{}" places.
#[macro_export]
macro_rules! tr {
    ($template:literal $(, $value:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($template), &[$(&$value as &dyn std::fmt::Display),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_fill_the_places_in_order_or_by_number() {
        assert_eq!(fill("{} of {} GB", &[&1.5, &6]), "1.5 of 6 GB");
        assert_eq!(fill("{1} sur {0}", &[&"a", &"b"]), "b sur a");
        assert_eq!(fill("no places", &[&1]), "no places");
        assert_eq!(fill("too few {} {}", &[&1]), "too few 1 {}");
    }

    #[test]
    fn language_codes_round_trip_and_unknown_codes_mean_english() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), language);
        }
        assert_eq!(Language::from_code("xx"), Language::English);
    }

    /// Every piece of interface text in these files, as (file, text).
    fn interface_text() -> Vec<(&'static str, String)> {
        let files = [
            ("app.rs", include_str!("app.rs")),
            ("ui/admin_view.rs", include_str!("ui/admin_view.rs")),
            ("ui/agenda_view.rs", include_str!("ui/agenda_view.rs")),
            ("ui/home_view.rs", include_str!("ui/home_view.rs")),
            ("ui/tools_view.rs", include_str!("ui/tools_view.rs")),
            ("ui/chat_view.rs", include_str!("ui/chat_view.rs")),
            ("ui/mail_view.rs", include_str!("ui/mail_view.rs")),
            ("ui/other_views.rs", include_str!("ui/other_views.rs")),
            ("ui/pc_view.rs", include_str!("ui/pc_view.rs")),
            ("ui/personas_view.rs", include_str!("ui/personas_view.rs")),
        ];
        let call = regex::Regex::new(r#"\b(?:t|tr!)\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let mut found = Vec::new();
        for (name, source) in files {
            for capture in call.captures_iter(source) {
                // Undo the escapes Rust applies to the literal.
                let text = capture[1].replace("\\\"", "\"").replace("\\n", "\n").replace("\\\\", "\\");
                found.push((name, text));
            }
        }
        found
    }

    #[test]
    fn every_interface_text_has_a_french_translation() {
        let missing: Vec<String> = interface_text().into_iter().filter(|(_, text)| !FRENCH.contains_key(text.as_str())).map(|(file, text)| format!("{file}: {text}")).collect();
        assert!(missing.is_empty(), "{} texts have no French translation:\n{}", missing.len(), missing.join("\n"));
    }

    #[test]
    fn translations_keep_the_same_places_for_values() {
        let places = |text: &str| text.matches('{').count();
        for (english, french) in crate::i18n_fr::TEXT {
            assert_eq!(places(english), places(french), "different number of {{}} in: {english}");
            assert!(!french.trim().is_empty(), "empty translation for: {english}");
        }
    }

    #[test]
    fn no_text_is_translated_twice() {
        let mut seen = std::collections::HashSet::new();
        for (english, _) in crate::i18n_fr::TEXT {
            assert!(seen.insert(english), "listed twice: {english}");
        }
    }
}
