//! Interface translations.
//!
//! The English text *is* the key, so code stays readable:
//!
//! ```ignore
//! ui.label(t!("Sign in"));
//! ui.label(t!("Playing {game}", game = name));
//! ```
//!
//! Other languages live in `locales/<code>.toml` as `"English" = "Translation"`.
//! Missing entries fall back to English. To add a language, add a file and a
//! [`Lang`] variant. Tests check that every `t!` string in the app has an
//! entry in every language, with the same `{placeholders}`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    English,
    Russian,
    French,
    Spanish,
    Chinese,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::English, Lang::French, Lang::Spanish, Lang::Russian, Lang::Chinese];

    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::Russian => "ru",
            Lang::French => "fr",
            Lang::Spanish => "es",
            Lang::Chinese => "zh",
        }
    }
    /// The language's own name.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::English => "English",
            Lang::Russian => "Русский",
            Lang::French => "Français",
            Lang::Spanish => "Español",
            Lang::Chinese => "简体中文",
        }
    }
    /// Name Steam's store API expects (`l=` parameter).
    pub fn steam_name(self) -> &'static str {
        match self {
            Lang::English => "english",
            Lang::Russian => "russian",
            Lang::French => "french",
            Lang::Spanish => "spanish",
            Lang::Chinese => "schinese",
        }
    }
    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| code.to_lowercase().starts_with(l.code()))
    }
    /// The system language if we have it, otherwise English.
    pub fn detect() -> Lang {
        sys_locale::get_locale().and_then(|l| Lang::from_code(&l)).unwrap_or(Lang::English)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn language() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::Russian,
        2 => Lang::French,
        3 => Lang::Spanish,
        4 => Lang::Chinese,
        _ => Lang::English,
    }
}

/// A language: Aurora's strings, then those of the Steam interface. Two files,
/// so that new strings of the one never meet new strings of the other.
macro_rules! locale {
    ($file:literal) => {
        concat!(include_str!(concat!("../locales/", $file)), "\n", include_str!(concat!("../locales/steam/", $file)))
    };
}

fn table(lang: Lang) -> Option<&'static HashMap<String, &'static str>> {
    static RU: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    static FR: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    static ES: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    static ZH: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    match lang {
        Lang::English => None,
        Lang::Russian => Some(RU.get_or_init(|| load(locale!("ru.toml")))),
        Lang::French => Some(FR.get_or_init(|| load(locale!("fr.toml")))),
        Lang::Spanish => Some(ES.get_or_init(|| load(locale!("es.toml")))),
        Lang::Chinese => Some(ZH.get_or_init(|| load(locale!("zh.toml")))),
    }
}

fn load(src: &str) -> HashMap<String, &'static str> {
    let parsed: toml::Table = toml::from_str(src).expect("valid locale file");
    parsed
        .into_iter()
        .filter_map(|(k, v)| {
            let s = v.as_str()?;
            let owned = if s.contains("SteamInRust") {
                s.replace("SteamInRust", BRAND)
            } else {
                s.to_string()
            };
            Some((k, &*Box::leak(owned.into_boxed_str())))
        })
        .collect()
}

/// The name the interface shows for the app.
pub const BRAND: &str = "Aurora";

/// "SteamInRust" in interface text becomes [`BRAND`]. Each changed string is
/// built once and kept (there are only so many labels).
fn rebrand(s: &'static str) -> &'static str {
    if !s.contains("SteamInRust") {
        return s;
    }
    static CACHE: OnceLock<std::sync::Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache.entry(s).or_insert_with(|| Box::leak(s.replace("SteamInRust", BRAND).into_boxed_str()))
}

fn strip_context(s: &str) -> &str {
    s.split_once('|').map_or(s, |(text, _)| text)
}

/// Translate a fixed English string. A trailing `|context` lets homographs
/// keep distinct translation keys and is stripped when falling back to English.
pub fn tr(english: &'static str) -> &'static str {
    if let Some(hit) = table(language()).and_then(|t| t.get(english).copied()) {
        // Locale entries are already rebranded at load time.
        return hit;
    }
    rebrand(strip_context(english))
}

/// Translate a string only known at runtime (e.g. an error from the engine).
pub fn tr_dyn(english: &str) -> String {
    if let Some(table) = table(language()) {
        if let Some(hit) = table.get(english) {
            return hit.to_string();
        }
        for template in WITH_VALUES {
            if let Some(mut values) = values(english, template) {
                values.iter_mut().filter(|v| v.0 == "why").for_each(|v| v.1 = tr_dyn(&v.1));
                return trf(template, &values);
            }
        }
    }
    let raw = strip_context(english);
    if raw.contains("SteamInRust") {
        raw.replace("SteamInRust", BRAND)
    } else {
        raw.to_string()
    }
}

/// Errors that have a value in them, mostly of a start, a download, a move, an upload or a group
/// chat. They come as whole sentences, so [`tr_dyn`] has to find the values in them again. What
/// stands for `why` is a sentence of its own.
const WITH_VALUES: [&str; 51] = [
    "Not enough disk space: needs {n} MB more",
    "{name} has no downloadable content for {system}",
    "download failed: {why}",
    "disk error: {why}",
    "bad data: {why}",
    "bad manifest: {why}",
    "decryption failed: {why}",
    "{path} is a link that would break in another folder. Nothing was moved.",
    "{path} changed while it was copied. Nothing was moved.",
    "{path} changed after it was copied and was kept. It may hold a newer save.",
    "Can't write to {path} ({why}). Nothing was moved.",
    "Could not make the link {path} ({why}). Drives with exFAT or FAT can't hold links.",
    "{game} is already running",
    "could not move {path}: {why}",
    "could not open {path}: {why}",
    "could not read {path}: {why}",
    "could not write {path}: {why}",
    "could not create {path}: {why}",
    "could not remove {path}: {why}",
    "destination game folder already exists at {path}",
    "Moving {name} was cut off. The game is still in {path}.",
    "{name} is in {library} again since it was moved. Its saves from before are still in {path}.",
    "Steam refused it (error {code})",
    "Couldn't join group chat: {why}",
    "Couldn't create group chat: {why}",
    "Couldn't invite friend to group: {why}",
    "Couldn't leave group chat: {why}",
    "Couldn't save group chat: {why}",
    "Couldn't rename group chat: {why}",
    "Couldn't update group tagline: {why}",
    "Couldn't create channel: {why}",
    "Couldn't rename channel: {why}",
    "Couldn't delete channel: {why}",
    "Couldn't create invite link: {why}",
    "Couldn't delete invite link: {why}",
    "Couldn't kick member: {why}",
    "Couldn't update ban state: {why}",
    "Couldn't update reaction: {why}",
    "Couldn't delete messages: {why}",
    "Couldn't save group notification settings: {why}",
    "Invalid invite link: {why}",
    "Message not sent: {why}",
    "Steam error {code}",
    "Steam storage rejected the upload ({why}).",
    "Steam Chat couldn't start the upload ({why}).",
    "Steam Chat rejected the upload session ({why}).",
    "Steam Chat couldn't deliver the attachment ({why}).",
    "completing cloud batch: {why}",
    "Couldn't start Steam: {why}",
    "Couldn't start Steam Link: {why}",
    "The official Steam client uses the account {name}, and Aurora uses another one. Sign in to Steam with Aurora's account, then try again.",
];

/// What stands in `text` where `template` has its placeholders.
fn values<'a>(text: &str, template: &'a str) -> Option<Vec<(&'a str, String)>> {
    // By turns a piece of text and a name.
    let mut pieces = template.split(['{', '}']);
    let mut rest = text.strip_prefix(pieces.next()?)?;
    let mut out = Vec::new();
    while let (Some(name), Some(after)) = (pieces.next(), pieces.next()) {
        let end = if after.is_empty() { rest.len() } else { rest.find(after)? };
        out.push((name, rest[..end].to_owned()));
        rest = &rest[end + after.len()..];
    }
    rest.is_empty().then_some(out)
}

/// `value` with `digits` decimals, after the decimal sign of the language.
pub fn decimal(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    match language() {
        Lang::French | Lang::Spanish | Lang::Russian => text.replace('.', ","),
        Lang::English | Lang::Chinese => text,
    }
}

/// Translate and fill `{name}` placeholders in a single scan without temporary format strings.
pub fn trf(english: &'static str, args: &[(&str, String)]) -> String {
    let tmpl = tr(english);
    let extra: usize = args.iter().map(|(_, v)| v.len()).sum();
    let mut out = String::with_capacity(tmpl.len() + extra);
    let mut rest = tmpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let name = &after[..close];
            if let Some((_, val)) = args.iter().find(|(k, _)| *k == name) {
                out.push_str(val);
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::tr($s)
    };
    ($s:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::trf($s, &[$((stringify!($k), ($v).to_string())),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_and_formats() {
        set_language(Lang::English);
        assert_eq!(t!("Sign in"), "Sign in");
        assert_eq!(t!("Playing {game}", game = "Dota 2"), "Playing Dota 2");
        assert_eq!(t!("Recommended|review"), "Recommended");
        assert_eq!(decimal(82.44, 1), "82.4");
        set_language(Lang::Russian);
        assert_eq!(t!("Sign in"), "Войти");
        assert_eq!(t!("Playing {game}", game = "Dota 2"), "Играет в Dota 2");
        assert_eq!(decimal(82.44, 1), "82,4");
        // The reason in an error is translated with it.
        assert_eq!(tr_dyn("Couldn't kick member: Steam error 14"), "Не удалось выгнать участника: ошибка Steam 14");
        // Every language survives the round trip through the stored number.
        for lang in Lang::ALL {
            set_language(lang);
            assert_eq!(language(), lang);
        }
        set_language(Lang::English);
    }

    #[test]
    fn steam_words_stand_beside_aurora() {
        let french = table(Lang::French).unwrap();
        assert_eq!((french["View"], french["View|steam"]), ("Voir", "Afficher"));
        assert_eq!(strip_context("View|steam"), "View");
    }

    #[test]
    fn dates_of_the_store_have_their_words() {
        // The short name of this month is "may" and "мая".
        let may = |lang| table(lang).unwrap()["May|month"];
        assert_eq!([Lang::Spanish, Lang::Russian, Lang::French].map(may), ["Mayo", "Май", "Mai"]);
        // They come from the store crate, whose strings are not collected below.
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            assert!(["Coming soon", "To be announced"].iter().all(|t| table(lang).unwrap().contains_key(*t)), "{lang:?}");
        }
    }

    #[test]
    fn errors_with_a_value_are_found_again() {
        let of = |text: &str| WITH_VALUES.iter().find_map(|t| values(text, t));
        assert_eq!(of("Not enough disk space: needs 12 MB more"), Some(vec![("n", "12".into())]));
        assert_eq!(of("Half-Life: Source has no downloadable content for Linux"), Some(vec![("name", "Half-Life: Source".into()), ("system", "Linux".into())]));
        assert_eq!(of("disk error: No space left (os error 28)"), Some(vec![("why", "No space left (os error 28)".into())]));
        assert_eq!(of("/games/a: b/pfx changed while it was copied. Nothing was moved."), Some(vec![("path", "/games/a: b/pfx".into())]));
        let link = "Could not make the link pfx/dosdevices/c: (Operation not permitted (os error 1)). Drives with exFAT or FAT can't hold links.";
        assert_eq!(of(link), Some(vec![("path", "pfx/dosdevices/c:".into()), ("why", "Operation not permitted (os error 1)".into())]));
        assert_eq!(of("Portal 2 is already running"), Some(vec![("game", "Portal 2".into())]));
        assert_eq!(of("could not move /games/a b: Permission denied (os error 13)"), Some(vec![("path", "/games/a b".into()), ("why", "Permission denied (os error 13)".into())]));
        let back = "Portal 2 is in /games/a again since it was moved. Its saves from before are still in /mnt/b/620.";
        assert_eq!(of(back), Some(vec![("name", "Portal 2".into()), ("library", "/games/a".into()), ("path", "/mnt/b/620".into())]));
        assert_eq!(of("Steam Chat rejected the upload session (403 Forbidden)."), Some(vec![("why", "403 Forbidden".into())]));
        assert_eq!(of("no content servers available"), None);
        assert_eq!(of("Couldn't start Steam Link: No such file or directory"), Some(vec![("why", "No such file or directory".into())]));
        assert_eq!(of("Couldn't kick member: Steam error 14"), Some(vec![("why", "Steam error 14".into())]));
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            assert!(WITH_VALUES.iter().all(|t| table(lang).unwrap().contains_key(*t)), "{lang:?}");
        }
    }

    #[test]
    fn system_locales_pick_a_language() {
        for code in ["zh", "zh-CN", "zh_CN.UTF-8", "zh-Hans-CN"] {
            assert_eq!(Lang::from_code(code), Some(Lang::Chinese), "{code}");
        }
        assert_eq!(Lang::from_code("fr-FR"), Some(Lang::French));
        assert_eq!(Lang::from_code("ja-JP"), None);
        assert_eq!(Lang::Chinese.steam_name(), "schinese");
    }

    /// Every language file has the same strings, so none falls behind.
    #[test]
    fn languages_have_the_same_strings() {
        let french = table(Lang::French).unwrap();
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            let table = table(lang).unwrap();
            let mut odd: Vec<&String> = french.keys().filter(|k| !table.contains_key(*k)).chain(table.keys().filter(|k| !french.contains_key(*k))).collect();
            odd.sort();
            assert!(odd.is_empty(), "{lang:?} and French don't have the same strings: {odd:?}");
        }
    }

    /// Every `t!("...")` in the app, as written in the code.
    fn app_strings() -> Vec<String> {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut keys: Vec<String> = Vec::new();
        let mut stack = vec![base.join("../../apps/desktop/src"), base.join("../../apps/installer/src"), base.join("../ui/src"), base.join("../video/src"), base.join("../voice/src")];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                let parts: Vec<&str> = src.split("t!(\"").collect();
                for (i, part) in parts.iter().enumerate().skip(1) {
                    // Skip `format!(`, `print!(` and similar.
                    if parts[i - 1].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    // A quote that belongs to the text has a backslash.
                    let Some((end, _)) = part.match_indices('"').find(|(i, _)| !part[..*i].ends_with('\\')) else { continue };
                    let key = part[..end].replace("\\\"", "\"");
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
        }
        keys
    }

    /// Every `t!("...")` in the app must have a translation in every language.
    #[test]
    fn every_language_covers_all_strings() {
        let keys = app_strings();
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            let table = table(lang).unwrap();
            let missing: Vec<&String> = keys.iter().filter(|k| !table.contains_key(k.as_str())).collect();
            assert!(missing.is_empty(), "missing {lang:?} strings:\n{}", missing.iter().map(|m| format!("\"{m}\" = \"\"")).collect::<Vec<_>>().join("\n"));
        }
    }

    /// A translation keeps the English text's `{placeholders}`, or the value
    /// would never be filled in (or the raw name would show).
    #[test]
    fn translations_keep_placeholders() {
        fn names(s: &str) -> Vec<&str> {
            let mut v: Vec<&str> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n)).collect();
            v.sort();
            v
        }
        let mut wrong = Vec::new();
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            for (key, value) in table(lang).unwrap() {
                if names(key) != names(value) {
                    wrong.push(format!("{lang:?}: \"{key}\" = \"{value}\""));
                }
            }
        }
        wrong.sort();
        assert!(wrong.is_empty(), "placeholders differ:\n{}", wrong.join("\n"));
    }
}
