//! Application localization (`Auto` / `zh-CN` / `en` / `tr`), Windows UI language detection,
//! thread-isolated test overrides, and localized dynamic text formatting.

use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

/// Persisted user language preference in `config.toml`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum LanguagePref {
    #[default]
    Auto,
    #[serde(alias = "zh_CN", alias = "zh")]
    ZhCn,
    #[serde(alias = "en_US", alias = "en-us")]
    En,
    #[serde(alias = "tr_TR", alias = "tr-tr")]
    Tr,
}

impl LanguagePref {
    pub fn index(self) -> i32 {
        match self {
            LanguagePref::Auto => 0,
            LanguagePref::ZhCn => 1,
            LanguagePref::En => 2,
            LanguagePref::Tr => 3,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => LanguagePref::ZhCn,
            2 => LanguagePref::En,
            3 => LanguagePref::Tr,
            _ => LanguagePref::Auto,
        }
    }

    pub fn resolve(self) -> Locale {
        match self {
            LanguagePref::Auto => detect_windows_locale(),
            LanguagePref::ZhCn => Locale::ZhCn,
            LanguagePref::En => Locale::En,
            LanguagePref::Tr => Locale::Tr,
        }
    }
}

/// Resolved concrete UI locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Locale {
    En = 1,
    ZhCn = 2,
    Tr = 3,
}

impl Locale {
    /// Bundled Slint catalog code (`ui/lang/<code>/LC_MESSAGES/apexpanel.po`, `"en"` for source).
    pub fn slint_code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh_CN",
            Locale::Tr => "tr",
        }
    }

    /// Maps a Windows `LANGID` (`GetUserDefaultUILanguage`) to a supported `Locale`.
    pub fn from_langid(langid: u16) -> Self {
        match langid & 0x03ff {
            0x04 => Locale::ZhCn,
            0x1f => Locale::Tr,
            _ => Locale::En,
        }
    }

    /// Maps a BCP-47 / POSIX locale tag (`"zh-CN"`, `"tr_TR"`, `"en-US"`, ...) to `Locale`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_tag(tag: &str) -> Self {
        let lower = tag.trim().to_ascii_lowercase();
        if lower.starts_with("zh") {
            Locale::ZhCn
        } else if lower.starts_with("tr") {
            Locale::Tr
        } else {
            Locale::En
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Locale::En),
            2 => Some(Locale::ZhCn),
            3 => Some(Locale::Tr),
            _ => None,
        }
    }
}

pub fn detect_windows_locale() -> Locale {
    // SAFETY: GetUserDefaultUILanguage takes no parameters and has no preconditions.
    let langid = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    Locale::from_langid(langid)
}

#[cfg(test)]
static GLOBAL_LOCALE: AtomicU8 = AtomicU8::new(Locale::Tr as u8);
#[cfg(not(test))]
static GLOBAL_LOCALE: AtomicU8 = AtomicU8::new(0);

thread_local! {
    static THREAD_LOCALE: Cell<Option<Locale>> = const { Cell::new(None) };
}

pub fn set_global_locale(loc: Locale) {
    #[cfg(test)]
    {
        THREAD_LOCALE.with(|c| c.set(Some(loc)));
    }
    #[cfg(not(test))]
    {
        GLOBAL_LOCALE.store(loc as u8, Ordering::Relaxed);
    }
}

pub fn locale() -> Locale {
    if let Some(loc) = THREAD_LOCALE.with(Cell::get) {
        return loc;
    }
    if let Some(loc) = Locale::from_u8(GLOBAL_LOCALE.load(Ordering::Relaxed)) {
        return loc;
    }
    let detected = detect_windows_locale();
    GLOBAL_LOCALE.store(detected as u8, Ordering::Relaxed);
    detected
}

#[cfg(test)]
pub fn with_locale<R>(loc: Locale, f: impl FnOnce() -> R) -> R {
    struct Guard(Option<Locale>);
    impl Drop for Guard {
        fn drop(&mut self) {
            THREAD_LOCALE.with(|c| c.set(self.0));
        }
    }
    let prev = THREAD_LOCALE.with(|c| c.replace(Some(loc)));
    let _g = Guard(prev);
    f()
}

#[inline]
pub fn pick<'a>(en: &'a str, zh: &'a str, tr: &'a str) -> &'a str {
    match locale() {
        Locale::En => en,
        Locale::ZhCn => zh,
        Locale::Tr => tr,
    }
}

pub const BUILTIN_DEFAULT_NAMES: [&str; 3] = ["Varsayılan", "Default", "默认"];

pub fn is_builtin_default_name(name: &str) -> bool {
    BUILTIN_DEFAULT_NAMES.contains(&name.trim())
}

pub fn default_profile_name() -> &'static str {
    pick("Default", "默认", "Varsayılan")
}

/// Maps a stored profile name to its UI display label: built-in default names localize to the
/// current UI language unless another profile in `all_raw` already uses that target name.
pub fn display_profile_name<'a>(raw: &'a str, all_raw: &[String]) -> &'a str {
    if is_builtin_default_name(raw) {
        let target = default_profile_name();
        if target == raw || !all_raw.iter().any(|n| n == target) {
            return target;
        }
    }
    raw
}

pub fn battery_alert_summary(notify: bool, thresholds: &[u8]) -> String {
    if !notify || thresholds.is_empty() {
        return pick(
            "Low-battery alerts are off.",
            "低电量提醒已关闭。",
            "Düşük pil bildirimleri kapalı.",
        )
        .into();
    }
    match locale() {
        Locale::En => match thresholds {
            [a] => format!("Alert at {a}%."),
            [a, b] => format!("Alerts at {a}% and {b}%."),
            many => {
                let head: Vec<String> = many[..many.len() - 1]
                    .iter()
                    .map(|v| format!("{v}%"))
                    .collect();
                format!("Alerts at {}, and {}%.", head.join(", "), many[many.len() - 1])
            }
        },
        Locale::ZhCn => {
            let list: Vec<String> = thresholds.iter().map(|v| format!("{v}%")).collect();
            format!("电量降至 {} 时提醒。", list.join("、"))
        }
        Locale::Tr => match thresholds {
            [a] => format!("%{a} düzeyinde bildirim."),
            [a, b] => format!("%{a} ve %{b} düzeylerinde bildirim."),
            many => {
                let head: Vec<String> = many[..many.len() - 1]
                    .iter()
                    .map(|v| format!("%{v}"))
                    .collect();
                format!("{} ve %{} düzeylerinde bildirim.", head.join(", "), many[many.len() - 1])
            }
        },
    }
}

/// Turkish locative suffix for slots 1..=5 (`D7`: scoped strictly to `Locale::Tr`).
pub fn turkish_slot_locative(slot1: u8) -> &'static str {
    match slot1 {
        1 | 2 => "'deki",
        _ => "'teki",
    }
}

/// Turkish ablative/dative suffixes on version numbers (`D7`: scoped strictly to `Locale::Tr`).
pub fn turkish_version_case(version: &str) -> (&'static str, &'static str) {
    let Some(n) = version.rsplit('.').next().and_then(|s| s.parse::<u32>().ok()) else {
        return ("den", "e");
    };
    let ones = n % 10;
    let tens = (n / 10) % 10;
    let key = if ones == 0 && tens != 0 {
        tens * 10
    } else {
        ones
    };
    match key {
        0 => ("dan", "a"),
        1 => ("den", "e"),
        2 => ("den", "ye"),
        3 => ("ten", "e"),
        4 => ("ten", "e"),
        5 => ("ten", "e"),
        6 => ("dan", "ya"),
        7 => ("den", "ye"),
        8 => ("den", "e"),
        9 => ("dan", "a"),
        10 => ("dan", "a"),
        20 => ("den", "ye"),
        30 => ("dan", "a"),
        40 => ("tan", "a"),
        50 => ("den", "ye"),
        60 => ("tan", "a"),
        70 => ("ten", "e"),
        80 => ("den", "e"),
        90 => ("dan", "a"),
        _ => ("den", "e"),
    }
}

pub fn format_backup_timestamp(
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
) -> Option<String> {
    const EN_MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const TR_MONTHS: [&str; 12] = [
        "Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara",
    ];
    let idx = usize::from(month.checked_sub(1)?);
    if idx >= 12 {
        return None;
    }
    Some(match locale() {
        Locale::En => format!("{day:02} {} {year:04}, {hour:02}:{minute:02}", EN_MONTHS[idx]),
        Locale::ZhCn => format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}"),
        Locale::Tr => format!("{day:02} {} {year:04}, {hour:02}:{minute:02}", TR_MONTHS[idx]),
    })
}

pub fn installer_update_text(from: Option<&str>, to: &str) -> String {
    match locale() {
        Locale::En => match from {
            None => format!("Installed ApexPanel will be updated to version {to}. Your settings will be preserved."),
            Some(v) if v == to => format!("Version {to} will be reinstalled. Your settings will be preserved."),
            Some(v) => format!("Will update from version {v} to {to}. Your settings will be preserved."),
        },
        Locale::ZhCn => match from {
            None => format!("已安装的 ApexPanel 将更新至版本 {to}，您的设置将保留。"),
            Some(v) if v == to => format!("将重新安装版本 {to}，您的设置将保留。"),
            Some(v) => format!("将从版本 {v} 更新至 {to}，您的设置将保留。"),
        },
        Locale::Tr => match from {
            None => format!("Kurulu ApexPanel {to} sürümüne güncellenecek. Ayarlarınız korunur."),
            Some(v) if v == to => format!("Sürüm {to} yeniden kurulacak. Ayarlarınız korunur."),
            Some(v) => {
                let (ablative, _) = turkish_version_case(v);
                let (_, dative) = turkish_version_case(to);
                format!("Sürüm {v}'{ablative} {to}'{dative} güncellenecek. Ayarlarınız korunur.")
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_langid_and_tags_resolve_to_expected_locales() {
        assert_eq!(Locale::from_langid(0x0804), Locale::ZhCn); // zh-CN
        assert_eq!(Locale::from_langid(0x0404), Locale::ZhCn); // zh-TW -> Chinese UI fallback
        assert_eq!(Locale::from_langid(0x041f), Locale::Tr);   // tr-TR
        assert_eq!(Locale::from_langid(0x0409), Locale::En);   // en-US
        assert_eq!(Locale::from_langid(0x0407), Locale::En);   // de-DE -> English fallback

        assert_eq!(Locale::from_tag("zh-CN"), Locale::ZhCn);
        assert_eq!(Locale::from_tag("tr_TR"), Locale::Tr);
        assert_eq!(Locale::from_tag("en-GB"), Locale::En);
        assert_eq!(Locale::from_tag("ja-JP"), Locale::En);
    }

    #[test]
    fn language_pref_roundtrips_indices_and_thread_override_restores() {
        for (i, p) in [
            (0, LanguagePref::Auto),
            (1, LanguagePref::ZhCn),
            (2, LanguagePref::En),
            (3, LanguagePref::Tr),
        ] {
            assert_eq!(p.index(), i);
            assert_eq!(LanguagePref::from_index(i), p);
        }
        assert_eq!(locale(), Locale::Tr);
        with_locale(Locale::ZhCn, || {
            assert_eq!(locale(), Locale::ZhCn);
            assert_eq!(pick("Save", "保存", "Kaydet"), "保存");
        });
        assert_eq!(locale(), Locale::Tr);
    }
}
