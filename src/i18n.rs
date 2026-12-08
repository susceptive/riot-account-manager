//! One JSON file per language in `locales/` (flat key -> text). To add a
//! language, drop `locales/<code>.json` next to `en.json` and add a line to
//! [`LANGUAGES`]. Missing keys fall back to English; the test below lists any
//! key a locale lacks.
//!
//! Placeholders are `{name}`, filled by [`I18n::tf`].

use std::collections::HashMap;

pub struct Language {
    pub code: &'static str,
    /// Name in its own language, shown in the picker.
    pub native: &'static str,
    source: &'static str,
}

macro_rules! lang {
    ($code:literal, $native:literal) => {
        Language {
            code: $code,
            native: $native,
            source: include_str!(concat!("../locales/", $code, ".json")),
        }
    };
}

/// Every language the Riot Client offers (from its `available_locales`).
pub const LANGUAGES: &[Language] = &[
    lang!("en", "English"),
    lang!("ar", "العربية"),
    lang!("cs", "Čeština"),
    lang!("de", "Deutsch"),
    lang!("el", "Ελληνικά"),
    lang!("es-ES", "Español (España)"),
    lang!("es-419", "Español (Latinoamérica)"),
    lang!("fr", "Français"),
    lang!("hu", "Magyar"),
    lang!("id", "Bahasa Indonesia"),
    lang!("it", "Italiano"),
    lang!("ja", "日本語"),
    lang!("ko", "한국어"),
    lang!("pl", "Polski"),
    lang!("pt-BR", "Português (Brasil)"),
    lang!("ro", "Română"),
    lang!("ru", "Русский"),
    lang!("th", "ไทย"),
    lang!("tr", "Türkçe"),
    lang!("vi", "Tiếng Việt"),
    lang!("zh-CN", "简体中文"),
    lang!("zh-TW", "繁體中文"),
];

fn parse(source: &str) -> HashMap<String, String> {
    serde_json::from_str(source).unwrap_or_default()
}

pub struct I18n {
    code: &'static str,
    strings: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

impl I18n {
    pub fn new(code: &str) -> Self {
        let lang = LANGUAGES
            .iter()
            .find(|l| l.code == code)
            .unwrap_or(&LANGUAGES[0]);
        Self {
            code: lang.code,
            strings: parse(lang.source),
            fallback: parse(LANGUAGES[0].source),
        }
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings
            .get(key)
            .or_else(|| self.fallback.get(key))
            .map(String::as_str)
            .unwrap_or(key)
    }

    pub fn tf(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut s = self.t(key).to_owned();
        for (name, value) in args {
            s = s.replace(&format!("{{{name}}}"), value);
        }
        s
    }
}

/// Picks the best supported language for a BCP-47 tag such as `tr-TR`, `es-MX` or `zh-Hant-HK`.
pub fn match_locale(tag: &str) -> &'static str {
    let tag = tag.replace('_', "-").to_ascii_lowercase();
    if let Some(l) = LANGUAGES
        .iter()
        .find(|l| l.code.to_ascii_lowercase() == tag)
    {
        return l.code;
    }
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    match primary {
        "es" if !rest.contains(&"es") => return "es-419",
        "zh" if rest
            .iter()
            .any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo")) =>
        {
            return "zh-TW";
        }
        _ => {}
    }
    LANGUAGES
        .iter()
        .find(|l| {
            l.code
                .split('-')
                .next()
                .is_some_and(|p| p.eq_ignore_ascii_case(primary))
        })
        .map_or(LANGUAGES[0].code, |l| l.code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_is_complete_and_valid() {
        let en: HashMap<String, String> =
            serde_json::from_str(LANGUAGES[0].source).expect("en.json is not valid JSON");
        for lang in LANGUAGES {
            let map: HashMap<String, String> = serde_json::from_str(lang.source)
                .unwrap_or_else(|e| panic!("{}.json is not valid JSON: {e}", lang.code));
            let mut missing: Vec<_> = en.keys().filter(|k| !map.contains_key(*k)).collect();
            missing.sort();
            assert!(missing.is_empty(), "{} is missing {missing:?}", lang.code);
            for (k, v) in &en {
                for ph in v
                    .split('{')
                    .skip(1)
                    .filter_map(|s| s.split_once('}'))
                    .map(|(p, _)| p)
                {
                    assert!(
                        map[k].contains(&format!("{{{ph}}}")),
                        "{}:{k} lacks placeholder {{{ph}}}",
                        lang.code
                    );
                }
            }
        }
    }

    #[test]
    fn locale_matching() {
        assert_eq!(match_locale("tr-TR"), "tr");
        assert_eq!(match_locale("pt-PT"), "pt-BR");
        assert_eq!(match_locale("es-ES"), "es-ES");
        assert_eq!(match_locale("es-MX"), "es-419");
        assert_eq!(match_locale("zh-Hant-HK"), "zh-TW");
        assert_eq!(match_locale("zh-CN"), "zh-CN");
        assert_eq!(match_locale("zh-SG"), "zh-CN");
        assert_eq!(match_locale("ar-SA"), "ar");
        assert_eq!(match_locale("sw-KE"), "en");
    }
}
