//! The language of the app. Texts are written in English in the sources, and looked up in a file
//! for the language that the user has chosen, or that the Mac is in.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use objc2::rc::Retained;
use objc2_foundation::{NSLocale, NSString};

use crate::app::text_setting;

/// The setting: the code of a language, or nothing for the one of the Mac.
pub const LANGUAGE: &str = "language";

pub struct Language {
    pub code: &'static str,
    /// In the language itself, so that everybody finds their own.
    pub name: &'static str,
    /// The file: English texts and what they are called in this language.
    texts: &'static str,
}

macro_rules! languages {
    ($($code:literal $name:literal,)*) => {
        [
            Language { code: "en", name: "English", texts: "{}" },
            $(Language {
                code: $code,
                name: $name,
                texts: include_str!(concat!("../languages/", $code, ".json")),
            },)*
        ]
    };
}

pub static LANGUAGES: [Language; 13] = languages![
    "es" "Español",
    "fr" "Français",
    "de" "Deutsch",
    "it" "Italiano",
    "nl" "Nederlands",
    "ko" "한국어",
    "ja" "日本語",
    "pt-BR" "Português (Brasil)",
    "vi" "Tiếng Việt",
    "zh-Hans" "简体中文",
    "zh-Hant" "繁體中文",
    "tr" "Türkçe",
];

/// The files as far as they were needed.
static TEXTS: [OnceLock<HashMap<String, String>>; LANGUAGES.len()] =
    [const { OnceLock::new() }; LANGUAGES.len()];

const UNKNOWN: usize = usize::MAX;
/// The place of the current language in the list, once it was needed.
static CURRENT: AtomicUsize = AtomicUsize::new(UNKNOWN);

/// The place of the language that `identifier`, like `pt-PT` or `zh_TW`, is closest to.
fn supported(identifier: &str) -> Option<usize> {
    let mut parts = identifier.split(['-', '_']);
    let language = parts.next().unwrap_or_default();
    let rest: Vec<_> = parts.collect();
    let is_traditional =
        !rest.contains(&"Hans") && rest.iter().any(|p| ["Hant", "TW", "HK", "MO"].contains(p));
    let code = match language {
        "zh" if is_traditional => "zh-Hant",
        "zh" => "zh-Hans",
        "pt" => "pt-BR",
        other => other,
    };
    LANGUAGES.iter().position(|language| language.code == code)
}

/// The first language that the user prefers and the app has. English if there is none.
fn first_supported(preferred: impl IntoIterator<Item = String>) -> usize {
    let mut preferred = preferred.into_iter();
    preferred.find_map(|own| supported(&own)).unwrap_or(0)
}

fn chosen() -> usize {
    let code = text_setting(LANGUAGE);
    let known = code.and_then(|code| LANGUAGES.iter().position(|known| known.code == code));
    known.unwrap_or_else(|| {
        first_supported(
            NSLocale::preferredLanguages()
                .iter()
                .map(|own| own.to_string()),
        )
    })
}

fn current() -> usize {
    match CURRENT.load(Ordering::Relaxed) {
        UNKNOWN => {
            update();
            CURRENT.load(Ordering::Relaxed)
        }
        current => current,
    }
}

/// Reads the setting again, and says whether the language is another one now.
pub fn update() -> bool {
    let new = chosen();
    CURRENT.swap(new, Ordering::Relaxed) != new
}

/// The translation of a text, or the text itself if there is none.
pub fn t(english: &'static str) -> &'static str {
    let number = current();
    let texts = TEXTS[number].get_or_init(|| {
        serde_json::from_str(LANGUAGES[number].texts).expect("a test reads every file")
    });
    texts.get(english).map_or(english, String::as_str)
}

/// Marks a text in a constant, which is translated where it is shown. This way, the test below
/// also finds it.
pub const fn later(english: &'static str) -> &'static str {
    english
}

/// Puts `values` in the places of the `{}`, one after the other.
pub fn fill(template: &str, values: &[&str]) -> String {
    let mut parts = template.split("{}");
    let mut text = parts.next().unwrap_or_default().to_string();
    for (part, value) in parts.zip(values) {
        text.push_str(value);
        text.push_str(part);
    }
    text
}

/// A language like `de-DE` as the user calls it.
pub fn name_of(code: &str) -> String {
    let code = NSString::from_str(code);
    let name = locale().localizedStringForLocaleIdentifier(&code);
    name.to_string()
}

/// For dates and numbers. The language alone does not say how the user writes them, so what is set
/// in macOS counts if it is about the same language.
pub fn locale() -> Retained<NSLocale> {
    let own = NSLocale::currentLocale();
    let current = current();
    if supported(&own.localeIdentifier().to_string()) == Some(current) {
        return own;
    }
    NSLocale::localeWithLocaleIdentifier(&NSString::from_str(LANGUAGES[current].code))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::*;

    fn choose(preferred: &[&str]) -> &'static str {
        LANGUAGES[first_supported(preferred.iter().map(|own| own.to_string()))].code
    }

    #[test]
    fn the_first_preferred_language_that_exists_is_used() {
        assert_eq!(choose(&["de-CH", "fr-CH"]), "de");
        assert_eq!(choose(&["sv-SE", "tr-TR", "en-US"]), "tr");
        assert_eq!(choose(&["pt-PT"]), "pt-BR");
        assert_eq!(choose(&["sv-SE"]), "en");
        assert_eq!(choose(&[]), "en");
    }

    #[test]
    fn chinese_is_chosen_by_its_script() {
        assert_eq!(choose(&["zh-Hans-CN"]), "zh-Hans");
        assert_eq!(choose(&["zh-Hans-HK"]), "zh-Hans");
        assert_eq!(choose(&["zh-Hant-TW"]), "zh-Hant");
        assert_eq!(choose(&["zh_HK"]), "zh-Hant");
        assert_eq!(choose(&["zh"]), "zh-Hans");
    }

    #[test]
    fn values_are_filled_in_in_order() {
        assert_eq!(fill("Saved {}", &["{} a"]), "Saved {} a");
        assert_eq!(fill("{} × {} pixels", &["3", "4"]), "3 × 4 pixels");
        assert_eq!(fill("Nothing", &[]), "Nothing");
    }

    /// The string that starts after the quotation mark at the start of `source`.
    fn literal(source: &str) -> String {
        let mut text = String::new();
        let mut letters = source.chars().skip(1).peekable();
        while let Some(letter) = letters.next() {
            match letter {
                '"' => break,
                '\\' => match letters.next() {
                    // Goes on in the next line.
                    Some('\n') => while letters.next_if(|l| l.is_whitespace()).is_some() {},
                    Some('n') => text.push('\n'),
                    Some(quoted @ ('"' | '\\')) => text.push(quoted),
                    other => panic!("the test does not know \\{other:?}"),
                },
                _ => text.push(letter),
            }
        }
        text
    }

    /// Every text that the sources translate.
    fn texts() -> BTreeSet<String> {
        let mut texts = BTreeSet::new();
        let folder = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        for file in folder.expect("the sources") {
            let source = fs::read_to_string(file.expect("a file").path()).expect("a source");
            let source = source.split("#[cfg(test)]").next().unwrap_or_default();
            for call in ["t(", "later("] {
                for (start, _) in source.match_indices(call) {
                    let before = source[..start].chars().next_back();
                    let rest = source[start + call.len()..].trim_start();
                    let is_name = before.is_some_and(|l| l.is_alphanumeric() || l == '_');
                    if !is_name && rest.starts_with('"') {
                        texts.insert(literal(rest));
                    }
                }
            }
        }
        texts
    }

    #[test]
    fn every_text_has_a_translation() {
        let texts = texts();
        assert!(texts.contains("Settings"));
        let places = |text: &str| text.matches("{}").count();
        for language in &LANGUAGES {
            let known: HashMap<String, String> =
                serde_json::from_str(language.texts).expect(language.code);
            // Empty until it is translated.
            if known.is_empty() {
                continue;
            }
            let missing: Vec<_> = texts.iter().filter(|t| !known.contains_key(*t)).collect();
            assert!(missing.is_empty(), "{} lacks {missing:#?}", language.code);
            for (english, text) in &known {
                assert_eq!(places(english), places(text), "{}: {text}", language.code);
            }
        }
    }
}
