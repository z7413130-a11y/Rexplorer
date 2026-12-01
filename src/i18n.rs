use std::collections::BTreeMap;
use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LanguagePreference {
    #[default]
    System,
    Russian,
    English,
}

impl LanguagePreference {
    pub(crate) const OPTIONS: [Self; 3] = [Self::System, Self::Russian, Self::English];

    pub(crate) fn from_key(key: &str) -> Self {
        match key {
            "ru" => Self::Russian,
            "en" => Self::English,
            _ => Self::System,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Russian => "ru",
            Self::English => "en",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::System => tr("settings.language.system"),
            Self::Russian => "Русский",
            Self::English => "English",
        }
    }

    pub(crate) fn resolve(self) -> Language {
        match self {
            Self::System => {
                Language::from_windows_ui_language(unsafe { GetUserDefaultUILanguage() })
            }
            Self::Russian => Language::Russian,
            Self::English => Language::English,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Language {
    Russian,
    English,
}

impl Language {
    fn from_windows_ui_language(lang_id: u16) -> Self {
        match lang_id & 0x03ff {
            0x19 => Self::Russian,
            _ => Self::English,
        }
    }

    fn catalog(self) -> &'static Catalog {
        static RU: OnceLock<Catalog> = OnceLock::new();
        static EN: OnceLock<Catalog> = OnceLock::new();
        match self {
            Self::Russian => RU.get_or_init(|| parse(include_str!("i18n/ru.tsv"))),
            Self::English => EN.get_or_init(|| parse(include_str!("i18n/en.tsv"))),
        }
    }

    pub(crate) fn text(self, key: &'static str) -> &'static str {
        self.catalog()
            .get(key)
            .or_else(|| Self::English.catalog().get(key))
            .map(String::as_str)
            .unwrap_or(key)
    }

    fn format(self, key: &'static str, args: &[&dyn Display]) -> String {
        interpolate(self.text(key), args)
    }
}

// Rexplorer has one UI locale. Background workers share it when formatting a message.
static ACTIVE: AtomicU8 = AtomicU8::new(Language::Russian as u8);

pub(crate) fn set_language(language: Language) {
    ACTIVE.store(language as u8, Ordering::Relaxed);
}

pub(crate) fn language() -> Language {
    match ACTIVE.load(Ordering::Relaxed) {
        id if id == Language::Russian as u8 => Language::Russian,
        _ => Language::English,
    }
}

pub(crate) fn tr(key: &'static str) -> &'static str {
    language().text(key)
}

pub(crate) fn trf(key: &'static str, args: &[&dyn Display]) -> String {
    language().format(key, args)
}

// Use only for app-defined input aliases such as Home and This PC.
pub(crate) fn matches_alias(input: &str, key: &'static str) -> bool {
    let input = input.to_lowercase();
    [Language::Russian, Language::English]
        .into_iter()
        .any(|locale| input == locale.text(key).to_lowercase())
}

type Catalog = BTreeMap<&'static str, String>;

// Each line is a stable key, a tab, and UTF-8 text. Newlines and literal
// backslashes use the standard escaped spellings. Spaces after the tab matter.
fn parse(source: &'static str) -> Catalog {
    let mut catalog = Catalog::new();
    for (key, value) in source.lines().filter_map(|line| line.split_once('\t')) {
        let mut decoded = String::new();
        let mut chars = value.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => decoded.push('\n'),
                    Some('r') => decoded.push('\r'),
                    Some('t') => decoded.push('\t'),
                    Some('\\') => decoded.push('\\'),
                    Some(other) => {
                        decoded.push('\\');
                        decoded.push(other);
                    }
                    None => decoded.push('\\'),
                }
            } else {
                decoded.push(ch);
            }
        }
        let previous = catalog.insert(key, decoded);
        debug_assert!(previous.is_none(), "duplicate localization key {key}");
    }
    catalog
}

// A catalog can reorder numbered placeholders. Values are written directly so braces,
// backslashes and other text in a real file name cannot become template syntax.
fn interpolate(template: &str, args: &[&dyn Display]) -> String {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(pos) = rest.find(['{', '}']) {
        output.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            output.push(rest.as_bytes()[0] as char);
            rest = &rest[2..];
            continue;
        }
        let placeholder = rest
            .strip_prefix('{')
            .and_then(|value| value.split_once('}'))
            .and_then(|(token, next)| Some((args.get(token.parse::<usize>().ok()?)?, next)));
        if let Some((arg, next)) = placeholder {
            let _ = write!(output, "{arg}");
            rest = next;
        } else {
            output.push(rest.as_bytes()[0] as char);
            rest = &rest[1..];
        }
    }
    output.push_str(rest);
    output
}

pub(crate) fn file_date(time: std::time::SystemTime) -> String {
    use chrono::{Datelike, Timelike};
    let date: chrono::DateTime<chrono::Local> = time.into();
    let locale = language();
    let day = date.day();
    let year = date.year();
    let month = locale.text(SHORT_MONTHS[(date.month() - 1) as usize]);
    let hour = date.hour();
    let minute = date.minute();
    match locale {
        Language::Russian => format!("{day:02} {month} {year}, {hour:02}:{minute:02}"),
        Language::English => format!("{month} {day:02}, {year}, {hour:02}:{minute:02}"),
    }
}

pub(crate) const MONTHS: [&str; 12] = [
    "date.january",
    "date.february",
    "date.march",
    "date.april",
    "date.may",
    "date.june",
    "date.july",
    "date.august",
    "date.september",
    "date.october",
    "date.november",
    "date.december",
];

const SHORT_MONTHS: [&str; 12] = [
    "date.jan",
    "date.feb",
    "date.mar",
    "date.apr",
    "date.may_short",
    "date.jun",
    "date.jul",
    "date.aug",
    "date.sep",
    "date.oct",
    "date.nov",
    "date.dec",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_keys_and_windows_fallback() {
        for preference in LanguagePreference::OPTIONS {
            assert_eq!(LanguagePreference::from_key(preference.key()), preference);
        }
        assert_eq!(
            LanguagePreference::from_key("legacy"),
            LanguagePreference::System
        );
        assert_eq!(
            Language::from_windows_ui_language(0x0419),
            Language::Russian
        );
        assert_eq!(
            Language::from_windows_ui_language(0x0809),
            Language::English
        );
        assert_eq!(
            Language::from_windows_ui_language(0x0411),
            Language::English
        );
        assert!(matches_alias("ГЛАВНАЯ", "navigation.home"));
        assert!(matches_alias("HOME", "navigation.home"));
        assert!(matches_alias("Этот компьютер", "navigation.this_pc"));
        assert!(matches_alias("This PC", "navigation.this_pc"));
    }

    #[test]
    fn catalogs_have_matching_keys_and_placeholders() {
        let ru = Language::Russian.catalog();
        let en = Language::English.catalog();
        assert_eq!(ru.keys().collect::<Vec<_>>(), en.keys().collect::<Vec<_>>());
        let placeholders = |text: &str| {
            let mut keys: Vec<usize> = text
                .split('{')
                .filter_map(|part| part.split_once('}')?.0.parse().ok())
                .collect();
            keys.sort_unstable();
            keys
        };
        for (key, russian) in ru {
            assert!(!russian.is_empty() && !en[key].is_empty(), "{key}");
            assert_eq!(placeholders(russian), placeholders(&en[key]), "{key}");
        }
        assert_eq!(Language::Russian.text("missing.key"), "missing.key");
    }

    #[test]
    fn translated_templates_reorder_values_without_reinterpreting_paths() {
        let path = r"C:\Общее\draft {1}.txt";
        assert_eq!(
            interpolate("{1} · {0}", &[&path, &4]),
            format!("4 · {path}")
        );
        assert_eq!(
            Language::English.format("date.no_year", &[&2, &"December"]),
            "December 2"
        );
        assert_eq!(
            Language::Russian.format("date.no_year", &[&2, &"декабря"]),
            "2 декабря"
        );
    }
}
