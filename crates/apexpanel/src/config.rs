//! `%APPDATA%\ApexPanel\config.toml` okuma, doğrulama ve yazma.

use crate::logic::screen_policy::MIN_AUTO_MINUTES;
use apex_proto::keys::{code_to_hex, is_supported, parse_code_hex, LEFT_CLICK};
use apex_proto::screen::LAYERS;
use apex_proto::{enabled_stage_count, first_enabled_stage, sanitize_slot_dpi, MAX_DPI_STAGES};
use apex_screen::Design;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// Aygıtın desteklediği tarama hızları (Hz).
const REPORT_RATES: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
pub const MAX_STAGES: usize = MAX_DPI_STAGES;

fn default_autostart_silent() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct Config {
    pub language: crate::i18n::LanguagePref,
    pub autostart: bool,
    #[serde(default = "default_autostart_silent")]
    pub autostart_silent: bool,
    pub battery: BatteryCfg,
    pub osd: OsdCfg,
    pub default_profile: String,
    pub pinned_profile: Option<String>,
    pub switch_delay_ms: u32,
    pub backup_path: Option<String>,
    /// Kablolu farede ayar yazma (varsayılan kapalı; `apexprobe wired-check --yaz` ile doğrulandıktan sonra
    /// açılır). İşçi başlangıçta okur: değişiklik uygulamanın yeniden başlatılmasını gerektirir.
    pub wired_write: bool,
    pub profiles: Vec<Profile>,
    pub games: Vec<GameBinding>,
    pub screen: ScreenCfg,
}

/// Stand ekranı ayarları.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct ScreenCfg {
    pub designs: Vec<Design>,
    /// Otomatik güncellenen panonun adı; `None` = kapalı (varsayılan).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_design: Option<String>,
    /// Otomatik panonun katmanı (0..=4).
    pub auto_layer: u8,
    /// İki otomatik yazma arası (dakika, en az 30).
    pub auto_min_minutes: u32,
    /// Standın saatini kendiliğinden eşitle.
    pub clock_sync: bool,
}

impl Default for ScreenCfg {
    fn default() -> Self {
        Self {
            designs: Vec::new(),
            auto_design: None,
            auto_layer: 0,
            auto_min_minutes: MIN_AUTO_MINUTES,
            clock_sync: true,
        }
    }
}

impl ScreenCfg {
    pub fn design(&self, name: &str) -> Option<&Design> {
        self.designs.iter().find(|d| d.name == name)
    }

    fn sanitize(&mut self, w: &mut Vec<String>) {
        use crate::i18n::{locale, Locale};
        if self.auto_layer >= LAYERS {
            let old = self.auto_layer;
            w.push(match locale() {
                Locale::En => format!("Screen slot {old} clamped to 5"),
                Locale::ZhCn => format!("屏幕槽位 {old} 已修正为 5"),
                Locale::Tr => format!("Ekran katmanı {old} yerine 5 yapıldı"),
            });
            self.auto_layer = LAYERS - 1;
        }
        let m = self.auto_min_minutes.clamp(MIN_AUTO_MINUTES, 24 * 60);
        if m != self.auto_min_minutes {
            let old = self.auto_min_minutes;
            w.push(match locale() {
                Locale::En => format!("Auto-screen interval {old} min clamped to {m} min"),
                Locale::ZhCn => format!("自动刷新间隔 {old} 分钟已修正为 {m} 分钟"),
                Locale::Tr => format!("Otomatik ekran aralığı {old} dk değeri {m} dk yapıldı"),
            });
            self.auto_min_minutes = m;
        }
        if let Some(name) = self.auto_design.clone() {
            if self.design(&name).is_none() {
                w.push(match locale() {
                    Locale::En => format!("Screen design '{name}' missing; auto-update disabled"),
                    Locale::ZhCn => format!("屏幕模板“{name}”不存在，已关闭自动刷新"),
                    Locale::Tr => {
                        format!("Ekran tasarımı '{name}' yok; otomatik güncelleme kapatıldı")
                    }
                });
                self.auto_design = None;
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct BatteryCfg {
    pub notify: bool,
    pub thresholds: Vec<u8>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum OsdPosition {
    BottomCenter,
    TopCenter,
    Center,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct OsdCfg {
    pub enabled: bool,
    pub duration_ms: u32,
    pub position: OsdPosition,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct Profile {
    pub name: String,
    pub dpi_stages: Vec<u32>,
    pub active_stage: u8,
    pub report_rate_hz: u32,
    pub debounce_ms: u8,
    pub lift_cutoff: u8,
    pub angle_snap: bool,
    /// 2.4G uyku süresi (saniye, 0 = uyumaz); `None` = farenin değerine dokunma.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep_s: Option<u16>,
    /// Tuş atamaları (fare girişleri 0..=5): boş = tuşlara dokunma; doluysa tam 6 eleman, her biri
    /// `"01 00 F0 00"` biçiminde hex. Doğrulama `sanitize`da.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct GameBinding {
    pub exe: String,
    pub profile: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: crate::i18n::LanguagePref::Auto,
            autostart: true,
            autostart_silent: true,
            battery: BatteryCfg::default(),
            osd: OsdCfg::default(),
            default_profile: "Varsayılan".into(),
            pinned_profile: None,
            switch_delay_ms: 1000,
            backup_path: None,
            wired_write: false,
            profiles: Vec::new(),
            games: Vec::new(),
            screen: ScreenCfg::default(),
        }
    }
}

impl Default for BatteryCfg {
    fn default() -> Self {
        Self {
            notify: true,
            thresholds: vec![20, 10],
        }
    }
}

impl Default for OsdCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_ms: 1500,
            position: OsdPosition::BottomCenter,
        }
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Varsayılan".into(),
            dpi_stages: vec![800, 1600, 3200],
            active_stage: 0,
            report_rate_hz: 1000,
            debounce_ms: 4,
            lift_cutoff: 1,
            angle_snap: false,
            sleep_s: None,
            keys: Vec::new(),
        }
    }
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("ApexPanel")
}

#[derive(Debug, PartialEq)]
pub enum LoadOutcome {
    Missing,
    /// Kırpma uyarıları (Türkçe).
    Loaded(Vec<String>),
    Broken(String),
}

/// Tuş atamalarını doğrular ve kanonik biçime (`01 00 F0 00`) getirir. Geçersizse (6 eleman değil,
/// hex bozuk) ya da hiçbir girişte sol tık yoksa alanı boşaltır (tuşlara dokunulmaz) ve uyarı döner.
fn sanitize_keys(name: &str, keys: &mut Vec<String>) -> Option<String> {
    use crate::i18n::{locale, Locale};
    if keys.is_empty() {
        return None;
    }
    let codes: Option<Vec<[u8; 4]>> = (keys.len() == apex_proto::keys::USER_KEYS)
        .then(|| keys.iter().map(|k| parse_code_hex(k)).collect())
        .flatten();
    let Some(codes) = codes else {
        keys.clear();
        return Some(match locale() {
            Locale::En => format!(
                "Profile '{name}': invalid button bindings (expected 6 entries formatted as \"01 00 F0 00\"); bindings were cleared"
            ),
            Locale::ZhCn => format!(
                "配置“{name}”：按键映射格式无效（需 6 项“01 00 F0 00”格式），未应用按键映射"
            ),
            Locale::Tr => format!(
                "Profil '{name}': tuş atamaları geçersiz (6 giriş ve \"01 00 F0 00\" biçimi gerekir), uygulanmadı"
            ),
        });
    };
    if !codes.contains(&LEFT_CLICK) {
        keys.clear();
        return Some(match locale() {
            Locale::En => format!("Profile '{name}': Left Click is not assigned; button bindings were cleared"),
            Locale::ZhCn => format!("配置“{name}”：未分配左键点击，未应用按键映射"),
            Locale::Tr => format!("Profil '{name}': Sol tık atanmamış; tuş atamaları uygulanmadı"),
        });
    }
    if let Some(bad) = codes.iter().find(|c| !is_supported(**c)) {
        let bad = code_to_hex(*bad);
        keys.clear();
        return Some(match locale() {
            Locale::En => format!("Profile '{name}': unsupported key code ({bad}); button bindings were cleared"),
            Locale::ZhCn => format!("配置“{name}”：不支持的按键代码（{bad}），未应用按键映射"),
            Locale::Tr => format!("Profil '{name}': desteklenmeyen tuş kodu ({bad}); tuş atamaları uygulanmadı"),
        });
    }
    *keys = codes.into_iter().map(code_to_hex).collect();
    None
}

/// Uyku süresi üst sınırı (saniye).
pub const SLEEP_MAX_S: u16 = 3600;

impl Profile {
    /// Profilde en az bir etkin (sıfır olmayan) fiziksel DPI yuvası var mı?
    pub fn has_usable_dpi(&self) -> bool {
        enabled_stage_count(&self.dpi_stages) > 0
    }
}

pub const PROFILE_NAME_MAX: usize = 32;

pub fn is_valid_saved_profile_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= PROFILE_NAME_MAX && !t.chars().any(char::is_control)
}

impl Config {
    pub fn load(path: &Path) -> (Config, LoadOutcome) {
        use crate::i18n::{locale, Locale};
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return (Config::default(), LoadOutcome::Missing)
            }
            Err(e) => {
                let msg = match locale() {
                    Locale::En => format!("Could not read file: {e}"),
                    Locale::ZhCn => format!("无法读取文件：{e}"),
                    Locale::Tr => format!("Dosya okunamadı: {e}"),
                };
                return (Config::default(), LoadOutcome::Broken(msg));
            }
        };
        match toml::from_str::<Config>(&text) {
            Ok(mut cfg) => {
                let warnings = cfg.sanitize();
                (cfg, LoadOutcome::Loaded(warnings))
            }
            Err(e) => {
                let msg = match locale() {
                    Locale::En => format!("Settings file is corrupted: {e}"),
                    Locale::ZhCn => format!("配置文件已损坏：{e}"),
                    Locale::Tr => format!("Ayar dosyası bozuk: {e}"),
                };
                (Config::default(), LoadOutcome::Broken(msg))
            }
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        // Windows'ta rename, var olan hedefin üstüne yazar (MOVEFILE_REPLACE_EXISTING).
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Geçersiz değerleri kırpar; yapılan düzeltmeleri etkin dilde uyarı olarak döndürür.
    pub fn sanitize(&mut self) -> Vec<String> {
        use crate::i18n::{locale, pick, Locale};
        let mut w = Vec::new();
        self.default_profile = self.default_profile.trim().to_string();
        if !self.default_profile.is_empty() && !is_valid_saved_profile_name(&self.default_profile) {
            let bad = std::mem::take(&mut self.default_profile);
            if self.profiles.is_empty() {
                self.default_profile = crate::i18n::default_profile_name().to_string();
            }
            w.push(match locale() {
                Locale::En => format!("Invalid default-profile '{bad}' was reset"),
                Locale::ZhCn => format!("无效的默认配置名称“{bad}”已重置"),
                Locale::Tr => format!("Geçersiz varsayılan profil adı '{bad}' sıfırlandı"),
            });
        }

        let d = self.switch_delay_ms.clamp(300, 10000);
        if d != self.switch_delay_ms {
            let old = self.switch_delay_ms;
            w.push(match locale() {
                Locale::En => format!("switch-delay-ms {old} clamped to {d}"),
                Locale::ZhCn => format!("switch-delay-ms {old} 已修正为 {d}"),
                Locale::Tr => format!("switch-delay-ms {old} değeri {d} olarak düzeltildi"),
            });
            self.switch_delay_ms = d;
        }
        let d = self.osd.duration_ms.clamp(500, 5000);
        if d != self.osd.duration_ms {
            let old = self.osd.duration_ms;
            w.push(match locale() {
                Locale::En => format!("osd duration-ms {old} clamped to {d}"),
                Locale::ZhCn => format!("osd duration-ms {old} 已修正为 {d}"),
                Locale::Tr => format!("osd duration-ms {old} değeri {d} olarak düzeltildi"),
            });
            self.osd.duration_ms = d;
        }

        let before = self.battery.thresholds.clone();
        self.battery.thresholds.retain(|&t| (1..=100).contains(&t));
        self.battery.thresholds.sort_unstable_by(|a, b| b.cmp(a));
        self.battery.thresholds.dedup();
        if before != self.battery.thresholds {
            w.push(
                pick(
                    "Battery thresholds adjusted (1–100, descending order)",
                    "低电量阈值已修正（范围 1–100，降序排列）",
                    "Pil eşikleri düzeltildi (1-100 aralığı, azalan sıra)",
                )
                .into(),
            );
        }

        for (idx, p) in self.profiles.iter_mut().enumerate() {
            let trimmed = p.name.trim();
            if trimmed.is_empty() {
                let fallback = format!("{}-{}", pick("Profile", "配置", "Profil"), idx + 1);
                w.push(match locale() {
                    Locale::En => format!("Empty profile name replaced with '{fallback}'"),
                    Locale::ZhCn => format!("空配置名称已替换为“{fallback}”"),
                    Locale::Tr => format!("Boş profil adı '{fallback}' olarak düzeltildi"),
                });
                p.name = fallback;
            } else if trimmed.len() != p.name.len() {
                p.name = trimmed.to_string();
            }
        }

        let mut seen: Vec<String> = Vec::new();
        let mut kept = Vec::with_capacity(self.profiles.len());
        for p in std::mem::take(&mut self.profiles) {
            if seen.contains(&p.name) {
                let n = &p.name;
                w.push(match locale() {
                    Locale::En => format!("Profile '{n}' defined multiple times; keeping the first"),
                    Locale::ZhCn => format!("配置“{n}”重复定义，已保留第一项"),
                    Locale::Tr => format!("Profil '{n}' birden çok kez tanımlı, ilki kullanılacak"),
                });
            } else {
                seen.push(p.name.clone());
                kept.push(p);
            }
        }
        self.profiles = kept;

        for p in &mut self.profiles {
            let name = p.name.clone();
            let dpi: Vec<u32> = p.dpi_stages.iter().map(|&v| sanitize_slot_dpi(v)).collect();
            if dpi != p.dpi_stages {
                w.push(match locale() {
                    Locale::En => format!(
                        "Profile '{name}': DPI values rounded to steps of 50 within 50–42000"
                    ),
                    Locale::ZhCn => format!(
                        "配置“{name}”：DPI 值已修正为 50–42000 范围内 50 的倍数"
                    ),
                    Locale::Tr => format!(
                        "Profil '{name}': DPI değerleri 50'nin katına ve 50-42000 aralığına düzeltildi"
                    ),
                });
                p.dpi_stages = dpi;
            }
            if p.dpi_stages.len() > MAX_STAGES {
                p.dpi_stages.truncate(MAX_STAGES);
                w.push(match locale() {
                    Locale::En => format!("Profile '{name}': at most {MAX_STAGES} DPI stages are used"),
                    Locale::ZhCn => format!("配置“{name}”：最多使用 {MAX_STAGES} 个 DPI 档位"),
                    Locale::Tr => format!("Profil '{name}': en fazla {MAX_STAGES} DPI kademesi kullanılır"),
                });
            }
            if !p.has_usable_dpi() {
                w.push(match locale() {
                    Locale::En => format!("Profile '{name}': DPI list is empty; profile will not be applied"),
                    Locale::ZhCn => format!("配置“{name}”：无可用 DPI 档位，不会下发该配置"),
                    Locale::Tr => format!("Profil '{name}': DPI listesi boş, profil uygulanmayacak"),
                });
                if p.active_stage != 0 {
                    p.active_stage = 0;
                    w.push(match locale() {
                        Locale::En => format!("Profile '{name}': active stage set to 0"),
                        Locale::ZhCn => format!("配置“{name}”：当前档位已重置为 0"),
                        Locale::Tr => format!("Profil '{name}': etkin kademe 0 yapıldı"),
                    });
                }
            } else if let Some(first) = first_enabled_stage(&p.dpi_stages) {
                if usize::from(p.active_stage) >= p.dpi_stages.len()
                    || p.dpi_stages[usize::from(p.active_stage)] == 0
                {
                    p.active_stage = first;
                    w.push(match locale() {
                        Locale::En => format!("Profile '{name}': active stage set to {first}"),
                        Locale::ZhCn => format!("配置“{name}”：当前档位已调整为 {first}"),
                        Locale::Tr => format!("Profil '{name}': etkin kademe {first} yapıldı"),
                    });
                }
            }
            if !REPORT_RATES.contains(&p.report_rate_hz) {
                let bad_hz = p.report_rate_hz;
                w.push(match locale() {
                    Locale::En => format!(
                        "Profile '{name}': polling rate {bad_hz} Hz unsupported; set to 1000 Hz"
                    ),
                    Locale::ZhCn => format!(
                        "配置“{name}”：不支持回报率 {bad_hz} Hz，已设为 1000 Hz"
                    ),
                    Locale::Tr => format!(
                        "Profil '{name}': tarama hızı {bad_hz} Hz desteklenmiyor, 1000 Hz yapıldı"
                    ),
                });
                p.report_rate_hz = 1000;
            }
            if let Some(msg) = sanitize_keys(&name, &mut p.keys) {
                w.push(msg);
            }
            let db = p.debounce_ms.min(50);
            if db != p.debounce_ms {
                let old = p.debounce_ms;
                w.push(match locale() {
                    Locale::En => format!("Profile '{name}': debounce {old} ms clamped to {db} ms"),
                    Locale::ZhCn => format!("配置“{name}”：按键消抖 {old} ms 已修正为 {db} ms"),
                    Locale::Tr => format!("Profil '{name}': debounce {old} ms değeri {db} ms yapıldı"),
                });
                p.debounce_ms = db;
            }
            if let Some(s) = p.sleep_s.filter(|&s| s > SLEEP_MAX_S) {
                w.push(match locale() {
                    Locale::En => format!(
                        "Profile '{name}': sleep timeout {s} s clamped to {SLEEP_MAX_S} s"
                    ),
                    Locale::ZhCn => format!(
                        "配置“{name}”：休眠时间 {s} 秒已修正为 {SLEEP_MAX_S} 秒"
                    ),
                    Locale::Tr => format!(
                        "Profil '{name}': uyku süresi {s} sn değeri {SLEEP_MAX_S} sn yapıldı"
                    ),
                });
                p.sleep_s = Some(SLEEP_MAX_S);
            }
        }

        for g in &self.games {
            if self.profile(&g.profile).is_none() {
                w.push(match locale() {
                    Locale::En => format!(
                        "Game '{}' is bound to missing profile '{}'; binding will be ignored",
                        g.exe, g.profile
                    ),
                    Locale::ZhCn => format!(
                        "程序“{}”绑定了不存在的配置“{}”，将被忽略",
                        g.exe, g.profile
                    ),
                    Locale::Tr => format!(
                        "Oyun '{}' var olmayan '{}' profiline bağlı, yok sayılacak",
                        g.exe, g.profile
                    ),
                });
            }
        }
        self.screen.sanitize(&mut w);
        w
    }

    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TmpDir(PathBuf);
    impl TmpDir {
        fn new(tag: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("apexpanel-test-{}-{}", tag, std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TmpDir(p)
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn old_config_without_screen_loads_with_auto_off() {
        let cfg: Config = toml::from_str("autostart = true\n").unwrap();
        assert_eq!(cfg.screen, ScreenCfg::default());
        assert_eq!(cfg.screen.auto_design, None);
        assert_eq!(cfg.screen.auto_min_minutes, 30);
        assert!(cfg.screen.clock_sync);
        assert!(cfg.autostart_silent, "legacy config defaults to silent startup");
        assert_eq!(cfg.language, crate::i18n::LanguagePref::Auto);
        let non_silent: Config =
            toml::from_str("autostart = false\nautostart-silent = false\nlanguage = \"zh-cn\"\n")
                .unwrap();
        assert!(!non_silent.autostart);
        assert!(!non_silent.autostart_silent);
        assert_eq!(non_silent.language, crate::i18n::LanguagePref::ZhCn);
        // Eski sürümün kaldırılan anahtarı yok sayılır.
        let old: Config = toml::from_str("[screen]\ngif-enabled = false\n").unwrap();
        assert_eq!(old.screen, ScreenCfg::default());
    }

    #[test]
    fn sanitize_clamps_screen_and_roundtrips() {
        let mut cfg = Config::default();
        cfg.screen.designs.push(Design {
            name: "Pano".into(),
            ..Design::default()
        });
        cfg.screen.auto_design = Some("Pano".into());
        cfg.screen.auto_layer = 9;
        cfg.screen.auto_min_minutes = 5;
        assert_eq!(cfg.sanitize().len(), 2);
        assert_eq!(cfg.screen.auto_layer, 4);
        assert_eq!(cfg.screen.auto_min_minutes, 30);
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("auto-min-minutes"), "{text}");
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), cfg);
        cfg.screen.auto_design = Some("Yok".into());
        assert_eq!(cfg.sanitize().len(), 1);
        assert_eq!(cfg.screen.auto_design, None);
    }

    #[test]
    fn wired_write_defaults_off_and_reads_kebab_key() {
        let t = TmpDir::new("wired-write");
        let path = t.0.join("config.toml");
        assert!(!Config::load(&path).0.wired_write);
        std::fs::write(&path, "wired-write = true\n").unwrap();
        assert!(Config::load(&path).0.wired_write);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let t = TmpDir::new("missing");
        let (cfg, out) = Config::load(&t.0.join("config.toml"));
        assert_eq!(out, LoadOutcome::Missing);
        assert!(cfg.autostart);
        assert!(cfg.battery.notify);
        assert_eq!(cfg.battery.thresholds, vec![20, 10]);
        assert!(cfg.osd.enabled);
        assert_eq!(cfg.osd.duration_ms, 1500);
        assert_eq!(cfg.osd.position, OsdPosition::BottomCenter);
        assert_eq!(cfg.default_profile, "Varsayılan");
        assert_eq!(cfg.pinned_profile, None);
        assert_eq!(cfg.switch_delay_ms, 1000);
        assert_eq!(cfg.backup_path, None);
        assert!(cfg.profiles.is_empty() && cfg.games.is_empty());
    }

    #[test]
    fn roundtrip_save_load() {
        let t = TmpDir::new("roundtrip");
        let path = t.0.join("config.toml");
        let mut cfg = Config {
            pinned_profile: Some("Oyun".into()),
            osd: OsdCfg {
                position: OsdPosition::TopCenter,
                ..OsdCfg::default()
            },
            profiles: vec![
                Profile::default(),
                Profile {
                    name: "Oyun".into(),
                    ..Profile::default()
                },
            ],
            games: vec![GameBinding {
                exe: "cs2.exe".into(),
                profile: "Oyun".into(),
            }],
            ..Config::default()
        };
        cfg.save(&path).unwrap();
        assert!(!path.with_extension("toml.tmp").exists());
        let (loaded, out) = Config::load(&path);
        assert_eq!(out, LoadOutcome::Loaded(vec![]));
        assert_eq!(loaded, cfg);
        // üzerine yazma da çalışır
        cfg.autostart = false;
        cfg.save(&path).unwrap();
        assert!(!Config::load(&path).0.autostart);
    }

    #[test]
    fn broken_toml_is_broken_and_untouched() {
        let t = TmpDir::new("broken");
        let path = t.0.join("config.toml");
        let bytes = b"autostart = [[[ bozuk\n\xc3\xa7";
        std::fs::write(&path, bytes).unwrap();
        let (cfg, out) = Config::load(&path);
        assert!(matches!(out, LoadOutcome::Broken(_)));
        assert_eq!(cfg, Config::default());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn sanitize_clamps() {
        let mut cfg = Config {
            switch_delay_ms: 10,
            osd: OsdCfg {
                duration_ms: 99999,
                ..OsdCfg::default()
            },
            battery: BatteryCfg {
                notify: true,
                thresholds: vec![10, 0, 150, 20, 20],
            },
            profiles: vec![
                Profile {
                    name: "A".into(),
                    dpi_stages: vec![30, 42100, 1625, 800, 800, 800, 800, 800, 800],
                    active_stage: 12,
                    report_rate_hz: 3000,
                    debounce_ms: 0,
                    ..Profile::default()
                },
                Profile {
                    name: "B".into(),
                    debounce_ms: 60,
                    ..Profile::default()
                },
            ],
            ..Config::default()
        };
        let w = cfg.sanitize();
        assert!(!w.is_empty());
        assert_eq!(cfg.switch_delay_ms, 300);
        assert_eq!(cfg.osd.duration_ms, 5000);
        assert_eq!(cfg.battery.thresholds, vec![20, 10]);
        let a = &cfg.profiles[0];
        assert_eq!(&a.dpi_stages[..3], &[50, 42000, 1600]);
        assert_eq!(a.dpi_stages.len(), 8);
        assert_eq!(a.active_stage, 0);
        assert_eq!(a.report_rate_hz, 1000);
        assert_eq!(a.debounce_ms, 0);
        assert_eq!(cfg.profiles[1].debounce_ms, 50);

        let mut dup = Config {
            profiles: vec![
                Profile::default(),
                Profile {
                    dpi_stages: vec![],
                    ..Profile::default()
                },
            ],
            ..Config::default()
        };
        let w = dup.sanitize();
        assert_eq!(dup.profiles.len(), 1);
        assert!(w.iter().any(|m| m.contains("birden çok")));
        let mut emp = Config {
            profiles: vec![Profile {
                dpi_stages: vec![],
                ..Profile::default()
            }],
            ..Config::default()
        };
        assert!(emp.sanitize().iter().any(|m| m.contains("DPI listesi boş")));

        let mut empty = Config::default();
        empty.sanitize();
        assert!(empty.profiles.is_empty());

        // Seyrek fiziksel DPI yuvaları (`0` kapalı yuva) olduğu gibi korunur; `0` boşluğa
        // işaret eden `active_stage` ilk etkin yuvaya çekilir.
        let mut sparse = Config {
            profiles: vec![
                Profile {
                    name: "Live".into(),
                    dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
                    active_stage: 2,
                    ..Profile::default()
                },
                Profile {
                    name: "GapActive".into(),
                    dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
                    active_stage: 0,
                    ..Profile::default()
                },
                Profile {
                    name: "AllZero".into(),
                    dpi_stages: vec![0, 0, 0],
                    active_stage: 1,
                    ..Profile::default()
                },
            ],
            ..Config::default()
        };
        let sw = sparse.sanitize();
        assert_eq!(
            sparse.profiles[0].dpi_stages,
            vec![0, 800, 1000, 0, 0, 0, 0, 0]
        );
        assert_eq!(sparse.profiles[0].active_stage, 2);
        assert_eq!(sparse.profiles[1].active_stage, 1);
        assert!(!sparse.profiles[2].has_usable_dpi());
        assert_eq!(sparse.profiles[2].active_stage, 0);
        assert!(sw.iter().any(|m| m.contains("GapActive") && m.contains("etkin kademe 1")));
        assert!(sw.iter().any(|m| m.contains("AllZero") && m.contains("DPI listesi boş")));
    }

    #[test]
    fn sleep_is_clamped_and_optional() {
        let mut cfg = Config {
            profiles: vec![
                Profile {
                    sleep_s: Some(5000),
                    ..Profile::default()
                },
                Profile {
                    name: "B".into(),
                    sleep_s: Some(0),
                    ..Profile::default()
                },
                Profile {
                    name: "C".into(),
                    ..Profile::default()
                },
            ],
            ..Config::default()
        };
        let w = cfg.sanitize();
        assert_eq!(cfg.profiles[0].sleep_s, Some(3600));
        assert_eq!(cfg.profiles[1].sleep_s, Some(0));
        assert_eq!(cfg.profiles[2].sleep_s, None);
        assert!(w.iter().any(|m| m.contains("uyku süresi")), "{w:?}");
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.profiles, cfg.profiles);
    }

    fn keys_profile(keys: &[&str]) -> Config {
        Config {
            profiles: vec![Profile {
                keys: keys.iter().map(|s| s.to_string()).collect(),
                ..Profile::default()
            }],
            ..Config::default()
        }
    }

    const DEFAULT_KEYS: [&str; 6] = [
        "01 00 F0 00",
        "01 00 F1 00",
        "01 00 F2 00",
        "01 00 F4 00",
        "01 00 F3 00",
        "14 00 00 00",
    ];

    #[test]
    fn keys_sanitize_rejects_bad_hex_and_length() {
        // Boş: dokunulmaz, uyarı yok.
        let mut c = keys_profile(&[]);
        assert!(c.sanitize().is_empty());
        // Geçerli: kanonik biçime (büyük harf, 2 hane) getirilir.
        let mut c = keys_profile(&[
            "01 00 f0 0",
            "01 00 F1 00",
            "01 00 F2 00",
            "01 00 F4 00",
            "01 00 F3 00",
            "14 00 00 00",
        ]);
        assert!(c.sanitize().is_empty());
        assert_eq!(c.profiles[0].keys, DEFAULT_KEYS);
        // Eksik / fazla eleman, bozuk hex, 4 bayttan uzun/kısa giriş: alan boşaltılır, uyarı verilir.
        let bad: Vec<Vec<&str>> = vec![
            DEFAULT_KEYS[..5].to_vec(),
            [&DEFAULT_KEYS[..], &["01 00 F0 00"]].concat(),
            [
                "ZZ 00 F0 00",
                "01 00 F1 00",
                "01 00 F2 00",
                "01 00 F4 00",
                "01 00 F3 00",
                "14 00 00 00",
            ]
            .to_vec(),
            [
                "01 00 F0",
                "01 00 F1 00",
                "01 00 F2 00",
                "01 00 F4 00",
                "01 00 F3 00",
                "14 00 00 00",
            ]
            .to_vec(),
            [
                "01 00 F0 00 00",
                "01 00 F1 00",
                "01 00 F2 00",
                "01 00 F4 00",
                "01 00 F3 00",
                "14 00 00 00",
            ]
            .to_vec(),
        ];
        for keys in bad {
            let mut c = keys_profile(&keys);
            let w = c.sanitize();
            assert!(c.profiles[0].keys.is_empty(), "{keys:?}");
            assert!(
                w.iter().any(|m| m.contains("tuş atamaları geçersiz")),
                "{keys:?}: {w:?}"
            );
        }
    }

    #[test]
    fn unsupported_key_codes_are_dropped_with_warning() {
        // Makro (09 ..) desteklenen bir tür değildir: tüm atama atılır.
        let mut c = keys_profile(&[
            "09 01 00 00",
            "01 00 F1 00",
            "01 00 F2 00",
            "01 00 F4 00",
            "01 00 F3 00",
            "01 00 F0 00",
        ]);
        let w = c.sanitize();
        assert!(c.profiles[0].keys.is_empty());
        assert!(
            w.iter()
                .any(|m| m.contains("desteklenmeyen tuş kodu (09 01 00 00)")),
            "{w:?}"
        );
    }

    #[test]
    fn left_click_must_remain() {
        // Sol tık hiçbir girişte yok: tüm atama atılır.
        let mut c = keys_profile(&[
            "00 00 00 00",
            "01 00 F1 00",
            "01 00 F2 00",
            "01 00 F4 00",
            "01 00 F3 00",
            "14 00 00 00",
        ]);
        let w = c.sanitize();
        assert!(c.profiles[0].keys.is_empty());
        assert!(
            w.iter()
                .any(|m| m.contains("Sol tık atanmamış; tuş atamaları uygulanmadı")),
            "{w:?}"
        );
        // Sol tık başka bir girişe taşınabilir (ör. 3'e): yeter ki bir yerde kalsın.
        let mut c = keys_profile(&[
            "01 00 F1 00",
            "01 00 F0 00",
            "01 00 F2 00",
            "01 00 F4 00",
            "01 00 F3 00",
            "14 00 00 00",
        ]);
        assert!(c.sanitize().is_empty());
        assert_eq!(c.profiles[0].keys.len(), 6);
    }

    #[test]
    fn keys_roundtrip_and_old_config_without_keys() {
        let t = TmpDir::new("keys");
        let path = t.0.join("config.toml");
        let cfg = keys_profile(&DEFAULT_KEYS);
        cfg.save(&path).unwrap();
        let (back, out) = Config::load(&path);
        assert_eq!(out, LoadOutcome::Loaded(vec![]));
        assert_eq!(back, cfg);
        // Boş `keys` dosyaya yazılmaz; `keys` olmayan eski dosya yüklenir.
        let plain = Config {
            profiles: vec![Profile::default()],
            ..Config::default()
        };
        plain.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("keys"));
        assert_eq!(Config::load(&path).0, plain);
    }

    #[test]
    fn games_to_missing_profile_reported() {
        let mut cfg = Config {
            profiles: vec![Profile::default()],
            games: vec![GameBinding {
                exe: "x.exe".into(),
                profile: "Yok".into(),
            }],
            ..Config::default()
        };
        let w = cfg.sanitize();
        assert!(w.iter().any(|m| m.contains("x.exe") && m.contains("Yok")));
    }

    #[test]
    fn large_profiles_roundtrip_and_failed_save_cleans_up_temp_file() {
        let profiles: Vec<Profile> = (0..240)
            .map(|i| Profile {
                name: format!("Profil-{i:03}"),
                dpi_stages: vec![0, 800 + (i % 10) * 50, 1600, 0, 0, 0, 0, 0],
                active_stage: 2,
                ..Profile::default()
            })
            .collect();
        let games: Vec<GameBinding> = (0..480)
            .map(|i| GameBinding {
                exe: format!("game_{i:03}.exe"),
                profile: format!("Profil-{:03}", i % 240),
            })
            .collect();
        let mut big = Config {
            default_profile: "Profil-000".into(),
            profiles,
            games,
            ..Config::default()
        };
        assert!(big.sanitize().is_empty());

        let t = TmpDir::new("big-and-fail");
        let ok_path = t.0.join("config.toml");
        big.save(&ok_path).unwrap();
        let (loaded, out) = Config::load(&ok_path);
        assert_eq!(out, LoadOutcome::Loaded(vec![]));
        assert_eq!(loaded.profiles.len(), 240);
        assert_eq!(loaded.games.len(), 480);

        // Hedef bir klasör olduğunda atomik rename başarısız olur ve `.toml.tmp` temizlenir.
        let blocked_target = t.0.join("dir_as_file.toml");
        std::fs::create_dir_all(&blocked_target).unwrap();
        assert!(big.save(&blocked_target).is_err());
        assert!(!blocked_target.with_extension("toml.tmp").exists());
    }
}
