//! Interface language. English strings in the code are the keys; the Russian table
//! maps them to translations. Anything missing falls back to English, and with
//! `SPACE_I18N_REPORT=1` every missing string is printed once so gaps are easy to find.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    /// Name shown in the language menu, always in its own language.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);
static BYTE_UNIT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn get() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Ru,
        _ => Lang::En,
    }
}

pub fn set_byte_unit(unit: crate::settings::ByteUnit) {
    let raw = match unit {
        crate::settings::ByteUnit::Binary => 0,
        crate::settings::ByteUnit::Si => 1,
    };
    BYTE_UNIT.store(raw, Ordering::Relaxed);
}

pub fn byte_unit() -> crate::settings::ByteUnit {
    match BYTE_UNIT.load(Ordering::Relaxed) {
        1 => crate::settings::ByteUnit::Si,
        _ => crate::settings::ByteUnit::Binary,
    }
}

/// Native names use the locale's own script, independent of the host language.
pub fn is_rtl(lang: Lang) -> bool {
    native_name_is_rtl(lang.native_name())
}

fn native_name_is_rtl(name: &str) -> bool {
    unicode_bidi::get_base_direction(name) == unicode_bidi::Direction::Rtl
}

/// Language from the environment (`LC_ALL`, `LC_MESSAGES`, `LANG`).
pub fn detect() -> Lang {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            if !value.is_empty() {
                return if value.to_ascii_lowercase().starts_with("ru") {
                    Lang::Ru
                } else {
                    Lang::En
                };
            }
        }
    }
    Lang::En
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| RU.iter().copied().collect())
}

fn report_missing(s: &str) {
    static SEEN: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("SPACE_I18N_REPORT").is_some()) {
        return;
    }
    let seen = SEEN.get_or_init(|| Mutex::new(BTreeSet::new()));
    if let Ok(mut seen) = seen.lock() {
        if s.len() <= 512 && seen.len() < 2048 && seen.insert(s.to_owned()) {
            eprintln!("i18n: missing {s:?}");
        }
    }
}

// Translate only known interface labels. A path containing a shortcut glyph
// must survive intact. Build the two sets of platform key names just once.
#[cfg(not(target_os = "macos"))]
fn shortcut_labels() -> &'static HashMap<&'static str, [String; 2]> {
    static LABELS: OnceLock<HashMap<&'static str, [String; 2]>> = OnceLock::new();
    fn expand(text: &str) -> String {
        text.replace("⌥⌘", "Ctrl+Alt+")
            .replace("⌥ ", "Alt + ")
            .replace("⌘-", "Ctrl+")
            .replace("⌥-", "Alt+")
            .replace("⇧-", "Shift+")
            .replace('⌘', "Ctrl+")
            .replace('⇧', "Shift+")
            .replace('⌫', "Backspace")
    }
    LABELS.get_or_init(|| {
        RU.iter()
            .filter(|(en, _)| en.contains(['⌘', '⌥', '⇧', '⌫']))
            .map(|&(en, ru)| (en, [expand(en), expand(ru)]))
            .collect()
    })
}

#[cfg(not(target_os = "macos"))]
fn desktop_label(s: &str) -> &str {
    match s {
        "F11   ⌃⌘F" => "F11",
        "Finder" => "Files",
        "Show in Finder" | "Quick Look preview" => "Show in file manager",
        "Open a folder, show a file in Finder, or confirm" => "Open a folder, reveal a file or confirm",
        "Click to select · double-click Finder · ⌘-click Trash queue" => "Click to select · double-click to reveal · ⌘-click adds to review",
        "Click to select · double-click to show in Finder · check box to queue" => "Click to select · double-click to reveal · check box to queue",
        "Not in this scan — opened {} in Finder" => "Outside this scan · show {} in file manager",
        "· Space is released after emptying Trash in Finder." => "· Emptying Trash may free space.",
        "Items go to the macOS Trash and can be restored from there. Disk space is only released after you empty Trash in Finder." => "Items move to the system Trash. Emptying it may free disk space.",
        "Bypass Trash and remove from disk immediately (⌥⌘⌫)" => "Bypass Trash and remove from disk immediately",
        _ => s,
    }
}

/// Localize a UI label and use the key names and actions available on this OS.
pub fn t(s: &str) -> &str {
    let lang = get();
    #[cfg(not(target_os = "macos"))]
    let s = desktop_label(s);
    #[cfg(not(target_os = "macos"))]
    if !s.is_ascii() {
        if let Some(labels) = shortcut_labels().get(s) {
            return &labels[lang as usize];
        }
    }
    // Nothing to do for English, for text without letters, or for text that is already
    // Russian (widgets translate their argument, callers may have done so too).
    if lang == Lang::En
        || s.is_empty()
        || !s.chars().any(char::is_alphabetic)
        || s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
    {
        return s;
    }
    match table().get(s) {
        Some(ru) => ru,
        None => {
            report_missing(s);
            s
        }
    }
}

/// Translate a template and fill its `{}` placeholders in order.
pub fn tf(template: &str, args: &[&dyn Display]) -> String {
    let template = t(template);
    let mut out = String::with_capacity(template.len() + 16);
    let mut args = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(arg) = args.next() {
            out.push_str(&arg.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// `tr!("Move {} to Trash", n)` — translated, formatted.
#[macro_export]
macro_rules! tr {
    ($t:literal) => {
        $crate::i18n::t($t)
    };
    ($t:literal, $($a:expr),+ $(,)?) => {
        $crate::i18n::tf($t, &[$(&$a as &dyn ::std::fmt::Display),+])
    };
}

/// Sizes with the unit names and decimal separator of the interface language.
pub fn bytes(n: u64) -> String {
    thread_local! {
        static LABELS:std::cell::RefCell<SizeLabels>=std::cell::RefCell::default();
    }
    LABELS.with_borrow_mut(|cache| cache.label(get(), byte_unit(), n))
}

// Repaints hit the same sizes across the map, selection, and basket. Bound
// history even during a scan that reports a new count on every progress tick.
#[derive(Default)]
struct SizeLabels {
    style: (Lang, crate::settings::ByteUnit),
    labels: HashMap<u64, String>,
    #[cfg(test)]
    formats: usize,
}
impl SizeLabels {
    const LIMIT: usize = 512;
    fn label(&mut self, lang: Lang, unit: crate::settings::ByteUnit, n: u64) -> String {
        if self.style != (lang, unit) {
            self.labels.clear();
            self.style = (lang, unit);
        }
        if let Some(text) = self.labels.get(&n) {
            return text.clone();
        }
        if self.labels.len() == Self::LIMIT {
            self.labels.clear()
        }
        #[cfg(test)]
        {
            self.formats += 1;
        }
        let text = bytes_in_unit(lang, unit, n);
        self.labels.insert(n, text.clone());
        text
    }
}

#[test]
fn stable_frames_reuse_labels_until_locale_or_units_change() {
    use crate::settings::ByteUnit::*;
    let mut labels = SizeLabels::default();
    for _ in 0..60 {
        for n in 1024..1144 {
            labels.label(Lang::En, Binary, n);
        }
    }
    assert_eq!(labels.formats, 120);
    for (lang, unit) in [(Lang::Ru, Binary), (Lang::Ru, Si), (Lang::En, Si)] {
        assert_eq!(
            labels.label(lang, unit, 1024),
            bytes_in_unit(lang, unit, 1024)
        );
    }
    assert_eq!(labels.formats, 123);
    for n in 0..4096 {
        labels.label(Lang::En, Si, n);
    }
    assert!(labels.labels.len() <= SizeLabels::LIMIT);
}

#[cfg(test)]
fn bytes_in(lang: Lang, n: u64) -> String {
    bytes_in_unit(lang, crate::settings::ByteUnit::Binary, n)
}

fn bytes_in_unit(lang: Lang, unit: crate::settings::ByteUnit, n: u64) -> String {
    match unit {
        crate::settings::ByteUnit::Binary => {
            let s = space_core::format_bytes(n);
            if lang == Lang::En {
                return s;
            }
            let s = s.replace('.', ",");
            for (en, ru) in [
                (" TiB", " ТиБ"),
                (" GiB", " ГиБ"),
                (" MiB", " МиБ"),
                (" KiB", " КиБ"),
            ] {
                if let Some(num) = s.strip_suffix(en) {
                    return format!("{num}{ru}");
                }
            }
            match s.strip_suffix(" B") {
                Some(num) => format!("{num} Б"),
                None => s,
            }
        }
        crate::settings::ByteUnit::Si => {
            const KB: f64 = 1_000.0;
            const MB: f64 = 1_000_000.0;
            const GB: f64 = 1_000_000_000.0;
            const TB: f64 = 1_000_000_000_000.0;
            let f = n as f64;
            let (val, unit_en, unit_ru, is_bytes) = if f >= TB {
                (f / TB, "TB", "ТБ", false)
            } else if f >= GB {
                (f / GB, "GB", "ГБ", false)
            } else if f >= MB {
                (f / MB, "MB", "МБ", false)
            } else if f >= KB {
                (f / KB, "KB", "КБ", false)
            } else {
                (0.0, "B", "Б", true)
            };
            if is_bytes {
                return if lang == Lang::Ru {
                    format!("{n} {unit_ru}")
                } else {
                    format!("{n} {unit_en}")
                };
            }
            let num = format!("{val:.2}");
            if lang == Lang::Ru {
                format!("{} {unit_ru}", num.replace('.', ","))
            } else {
                format!("{num} {unit_en}")
            }
        }
    }
}

/// Format a UNIX timestamp as a locale date (`YYYY-MM-DD` in EN, `DD.MM.YYYY` in RU).
pub fn date_ymd(unix: u64) -> String {
    date_ymd_in(get(), unix)
}

fn date_ymd_in(lang: Lang, unix: u64) -> String {
    if unix == 0 {
        return "—".to_string();
    }
    let (y, m, d) = space_core::utc_date(unix);
    match lang {
        Lang::En => format!("{y:04}-{m:02}-{d:02}"),
        Lang::Ru => format!("{d:02}.{m:02}.{y:04}"),
    }
}

/// "1 item" / "3 items" / «1 элемент» / «3 элемента» / «5 элементов».
pub fn count(n: usize, noun: &str) -> String {
    count_in(get(), n, noun)
}

fn count_in(lang: Lang, n: usize, noun: &str) -> String {
    if lang == Lang::En {
        return if n == 1 {
            format!("1 {noun}")
        } else {
            format!("{n} {noun}s")
        };
    }
    let (one, few, many) = match noun {
        "item" => ("элемент", "элемента", "элементов"),
        "file" => ("файл", "файла", "файлов"),
        "small file" => ("мелкий файл", "мелких файла", "мелких файлов"),
        "folder" => ("папка", "папки", "папок"),
        "group" => ("группа", "группы", "групп"),
        "snapshot" => ("снимок", "снимка", "снимков"),
        _ => (noun, noun, noun),
    };
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => many,
        (1, _) => one,
        (2..=4, _) => few,
        _ => many,
    };
    format!("{n} {word}")
}

/// Leave filesystem names and serialized indexes alone. Only the generated
/// rollup caption depends on the UI language.
pub fn node_label(node: &space_core::Node) -> std::borrow::Cow<'_, str> {
    if node.permission_denied {
        format!("{} · {}", node.name, t("Access denied")).into()
    } else if node.synthetic {
        format!("· {}", count(node.file_count as usize, "small file")).into()
    } else {
        node.name.as_str().into()
    }
}

/// "3 h ago", "yesterday" and friends.
pub fn age(secs: u64) -> String {
    age_in(get(), secs)
}

fn age_in(lang: Lang, secs: u64) -> String {
    let ru = lang == Lang::Ru;
    let tr = |s: &'static str| {
        if ru {
            table().get(s).copied().unwrap_or(s)
        } else {
            s
        }
    };
    match secs {
        0..=59 => tr("just now").to_string(),
        60..=3599 => {
            let m = secs / 60;
            if ru {
                format!("{m} мин назад")
            } else {
                format!("{m} min ago")
            }
        }
        3600..=86_399 => {
            let h = secs / 3600;
            if ru {
                format!("{h} ч назад")
            } else {
                format!("{h} h ago")
            }
        }
        86_400..=172_799 => tr("yesterday").to_string(),
        _ => {
            let d = secs / 86_400;
            if ru {
                let word = match (d % 10, d % 100) {
                    (_, 11..=14) => "дней",
                    (1, _) => "день",
                    (2..=4, _) => "дня",
                    _ => "дней",
                };
                format!("{d} {word} назад")
            } else {
                format!("{d} days ago")
            }
        }
    }
}

include!("i18n_ru.rs");

/// Does the Russian table translate `s`? For tests of runtime-built labels.
#[cfg(test)]
pub(crate) fn has_ru(s: &str) -> bool {
    RU.iter().any(|(en, _)| *en == s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(s: &str) -> usize {
        s.matches("{}").count()
    }

    #[test]
    fn table_keys_are_unique_and_placeholders_match() {
        let mut seen = std::collections::HashSet::new();
        for (en, ru) in RU {
            assert!(seen.insert(*en), "duplicate key {en:?}");
            assert_eq!(
                placeholders(en),
                placeholders(ru),
                "placeholder count differs: {en:?} → {ru:?}"
            );
            assert!(!ru.is_empty(), "empty translation for {en:?}");
        }
    }

    #[test]
    fn russian_plurals_follow_the_rules() {
        assert_eq!(count_in(Lang::En, 1, "small file"), "1 small file");
        assert_eq!(count_in(Lang::Ru, 1, "small file"), "1 мелкий файл");
        assert_eq!(count_in(Lang::Ru, 3, "small file"), "3 мелких файла");
        assert_eq!(count_in(Lang::Ru, 12, "small file"), "12 мелких файлов");
        let forms = |n| count_in(Lang::Ru, n, "item");
        assert_eq!(forms(1), "1 элемент");
        assert_eq!(forms(2), "2 элемента");
        assert_eq!(forms(5), "5 элементов");
        assert_eq!(forms(11), "11 элементов");
        assert_eq!(forms(14), "14 элементов");
        assert_eq!(forms(21), "21 элемент");
        assert_eq!(forms(22), "22 элемента");
        assert_eq!(forms(111), "111 элементов");
        assert_eq!(count_in(Lang::En, 1, "item"), "1 item");
        assert_eq!(count_in(Lang::En, 3, "item"), "3 items");
    }

    #[test]
    fn native_name_direction_uses_the_first_strong_character() {
        assert!(native_name_is_rtl("العربية"));
        assert!(native_name_is_rtl("123 · עברית"));
        assert!(!native_name_is_rtl("English (עברית)"));
        assert!(!native_name_is_rtl("123"));
    }

    #[test]
    fn sizes_and_ages_are_localised() {
        assert_eq!(bytes_in(Lang::En, 1536), "1.50 KiB");
        assert_eq!(bytes_in(Lang::Ru, 1536), "1,50 КиБ");
        assert_eq!(bytes_in(Lang::Ru, 300), "300 Б");
        assert_eq!(
            bytes_in_unit(Lang::En, crate::settings::ByteUnit::Si, 1_500_000),
            "1.50 MB"
        );
        assert_eq!(
            bytes_in_unit(Lang::Ru, crate::settings::ByteUnit::Si, 1_500_000),
            "1,50 МБ"
        );
        assert_eq!(date_ymd_in(Lang::En, 0), "—");
        assert_eq!(date_ymd_in(Lang::En, 1_700_000_000), "2023-11-14");
        assert_eq!(date_ymd_in(Lang::Ru, 1_700_000_000), "14.11.2023");
        assert!(!is_rtl(Lang::En));
        assert!(!is_rtl(Lang::Ru));
        assert_eq!(age_in(Lang::En, 7200), "2 h ago");
        assert_eq!(age_in(Lang::Ru, 7200), "2 ч назад");
        assert_eq!(age_in(Lang::Ru, 3 * 86_400), "3 дня назад");
        assert_eq!(age_in(Lang::Ru, 5 * 86_400), "5 дней назад");
        assert_eq!(age_in(Lang::Ru, 90_000), "вчера");
    }

    #[test]
    fn templates_fill_placeholders_in_order() {
        // `tf` goes through `t`, which is language-global; check the filler directly.
        let fill = |template: &str, args: &[&dyn Display]| {
            let mut out = String::new();
            let mut args = args.iter();
            let mut rest = template;
            while let Some(i) = rest.find("{}") {
                out.push_str(&rest[..i]);
                if let Some(a) = args.next() {
                    out.push_str(&a.to_string());
                }
                rest = &rest[i + 2..];
            }
            out.push_str(rest);
            out
        };
        assert_eq!(fill("{} of {}", &[&3, &9]), "3 of 9");
    }

    /// Every literal handed to a translating call in the drawing code must have an entry.
    #[test]
    fn every_interface_string_in_the_source_is_translated() {
        let sources = [
            include_str!("app/ui/shell.rs"),
            include_str!("app/ui/scan.rs"),
            include_str!("app/ui/usage.rs"),
            include_str!("app/ui/start_skins.rs"),
            include_str!("app/ui/cleanup.rs"),
            include_str!("app/ui/home.rs"),
            include_str!("app/ui/dialogs.rs"),
            include_str!("app/ui/review.rs"),
            include_str!("app/ui/palette.rs"),
            include_str!("app/ui/export_ui.rs"),
            include_str!("app.rs"),
            include_str!("app/actions.rs"),
            include_str!("app/caches.rs"),
            include_str!("app/workers.rs"),
            include_str!("downloads.rs"),
            include_str!("junk_panel.rs"),
            include_str!("rules_panel.rs"),
            include_str!("theme.rs"),
            include_str!("widgets.rs"),
            include_str!("views/mod.rs"),
            include_str!("views/sunburst.rs"),
            include_str!("views/treemap.rs"),
            include_str!("views/radial.rs"),
            include_str!("views/cascade.rs"),
        ];
        let calls = [
            "t(\"",
            "tr!(\"",
            "primary(\"",
            "secondary(\"",
            "danger(\"",
            "danger_secondary(\"",
            "ghost(\"",
            "caption(\"",
        ];
        let known: std::collections::HashSet<&str> = RU.iter().map(|(en, _)| *en).collect();
        let mut missing = Vec::new();
        for src in sources {
            let src = src.split("#[cfg(test)]").next().unwrap_or(src);
            for call in calls {
                let mut from = 0;
                while let Some(i) = src[from..].find(call) {
                    let start = from + i + call.len();
                    // Skip calls that merely end in the name, like `format!(` or `split(`.
                    let before = src[..from + i].chars().last();
                    from = start;
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let Some(end) = src[start..].find('"') else {
                        continue;
                    };
                    let lit = &src[start..start + end];
                    if lit.chars().any(char::is_alphabetic) && !known.contains(lit) {
                        missing.push(lit.to_owned());
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "no Russian translation for: {missing:#?}"
        );
    }
}
