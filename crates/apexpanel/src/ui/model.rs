//! Ayar penceresinin düzenleme durumu (Slint'siz, birim testli): yerel `Config` kopyası, düzenlenen
//! profil ve "kaydedilmedi" bayrağı; DPI kademesi düzenleme yardımcıları.

use super::client::ClientError;
use crate::config::{Config, GameBinding, OsdPosition, Profile, MAX_STAGES};
use crate::ipc::StatusData;

const DPI_MIN: u32 = 50;
const DPI_MAX: u32 = 42000;
const NEW_STAGE_STEP: u32 = 400;
/// Pil eşiği sayısı üst sınırı.
pub const MAX_THRESHOLDS: usize = 4;
const OSD_DURATION_RANGE: (u32, u32) = (500, 5000);

/// Pencerenin düzenlediği durum. Sayfalar `cfg` üzerinde değişiklik yapar ve `dirty` işaretler;
/// "Kaydet ve uygula" sonrası `replace_saved`, "Geri al" ile `revert` çağrılır.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditState {
    pub cfg: Config,
    /// Düzenlenen profilin adı (`cfg.profiles` içinde yoksa hiçbir profil seçili sayılmaz).
    pub selected: String,
    pub dirty: bool,
    /// Son alınan (kaydedilmiş) config; "Geri al" buna döner.
    pub saved: Config,
}

impl EditState {
    pub fn new(cfg: Config) -> Self {
        let selected = default_selection(&cfg);
        EditState {
            saved: cfg.clone(),
            cfg,
            selected,
            dirty: false,
        }
    }

    /// `set_config` cevabı (seçim mümkünse korunur): gönderilen kopya hâlâ yereldekiyle aynıysa hub'ın döndürdüğü (doğrulanmış)
    /// config yerine geçer; kullanıcı bu arada düzenlemişse düzenleme korunur, `dirty` kalır.
    pub fn apply_saved(&mut self, sent: &Config, returned: Config) {
        if self.cfg == *sent {
            self.reload(returned);
        } else {
            self.saved = returned;
            self.dirty = true;
        }
    }

    /// Son alınan config'e döner.
    pub fn revert(&mut self) {
        let saved = self.saved.clone();
        self.reload(saved);
    }

    fn reload(&mut self, cfg: Config) {
        if cfg.profile(&self.selected).is_none() {
            self.selected = default_selection(&cfg);
        }
        self.saved = cfg.clone();
        self.cfg = cfg;
        self.dirty = false;
    }

    pub fn profile(&self) -> Option<&Profile> {
        self.cfg.profile(&self.selected)
    }

    /// Seçili profili değiştirir ve `dirty` işaretler; profil yoksa `None`.
    #[cfg(test)]
    pub fn edit<R>(&mut self, f: impl FnOnce(&mut Profile) -> R) -> Option<R> {
        let sel = self.selected.clone();
        self.edit_profile(&sel, f)
    }

    /// Adı verilen profili değiştirir ve `dirty` işaretler; profil yoksa `None` (uzun süren bir
    /// isteğin cevabı geldiğinde hedef profil silinmiş ya da yeniden adlandırılmış olabilir).
    pub fn edit_profile<R>(&mut self, name: &str, f: impl FnOnce(&mut Profile) -> R) -> Option<R> {
        let p = self.cfg.profiles.iter_mut().find(|p| p.name == name)?;
        let r = f(p);
        self.dirty = true;
        Some(r)
    }

    /// Arka plandan yeni çekilen config'i (kaydedilmiş durum) alır: kullanıcı bir şey düzenlemediyse
    /// (`dirty` değil) ve içerik değiştiyse yerel kopyanın yerini alır. Değiştiyse `true`.
    pub fn sync_saved(&mut self, fresh: Config) -> bool {
        if self.dirty || fresh == self.saved {
            return false;
        }
        self.reload(fresh);
        true
    }

    /// `pin` cevabı: hub sabitlemeyi kaydetti. Kaydedilmiş kopya her zaman güncellenir; yerel kopya
    /// yalnızca düzenlenmemişse (`dirty` değil) ve hedef profil hâlâ varsa. Hedef (yerelde) yoksa
    /// ya da düzenleme varsa yerel kopya olduğu gibi kalır.
    pub fn apply_pin(&mut self, name: Option<String>) {
        let exists = |cfg: &Config| name.as_deref().is_none_or(|n| cfg.profile(n).is_some());
        if exists(&self.saved) {
            self.saved.pinned_profile = name.clone();
        }
        if !self.dirty && exists(&self.cfg) {
            self.cfg.pinned_profile = name;
        }
    }

    pub fn profile_names(&self) -> Vec<String> {
        self.cfg.profiles.iter().map(|p| p.name.clone()).collect()
    }

    /// Yeni profil açar (`from` verilirse kopyası), seçer ve `dirty` işaretler.
    pub fn create_profile(&mut self, name: &str, from: Option<&str>) -> Result<(), String> {
        create_profile(&mut self.cfg, name, from)?;
        self.selected = name.trim().to_string();
        self.dirty = true;
        Ok(())
    }

    /// Profili yeniden adlandırır; seçili profil buysa seçim yeni adı izler.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        rename_profile(&mut self.cfg, old, new)?;
        if self.selected == old {
            self.selected = new.trim().to_string();
        }
        self.dirty = true;
        Ok(())
    }

    /// Profili siler (bağlı oyun sayısı döner); seçili profil silindiyse varsayılana düşer.
    pub fn delete_profile(&mut self, name: &str) -> Result<usize, String> {
        let n = delete_profile(&mut self.cfg, name)?;
        if self.selected == name {
            self.selected = default_selection(&self.cfg);
        }
        self.dirty = true;
        Ok(n)
    }

    /// Varsayılan profili değiştirir; değişiklik varsa `dirty` işaretler.
    pub fn set_default(&mut self, name: &str) {
        if self.cfg.profile(name).is_some() && self.cfg.default_profile != name {
            self.cfg.default_profile = name.to_string();
            self.dirty = true;
        }
    }

    /// Geçiş gecikmesini 300–10000 ms'ye kırparak yazar; değişiklik varsa `dirty` işaretler.
    pub fn set_switch_delay(&mut self, ms: u32) {
        let ms = ms.clamp(SWITCH_DELAY_RANGE.0, SWITCH_DELAY_RANGE.1);
        if self.cfg.switch_delay_ms != ms {
            self.cfg.switch_delay_ms = ms;
            self.dirty = true;
        }
    }

    /// Pil bildirimini açar/kapatır; değişiklik varsa `dirty` işaretler.
    pub fn set_battery_notify(&mut self, notify: bool) {
        if self.cfg.battery.notify != notify {
            self.cfg.battery.notify = notify;
            self.dirty = true;
        }
    }

    /// Pil eşiği ekler (1–100, yinelenemez, en çok 4); başarıda `dirty` işaretler.
    pub fn add_threshold(&mut self, pct: u8) -> Result<(), String> {
        add_threshold(&mut self.cfg, pct)?;
        self.dirty = true;
        Ok(())
    }

    /// Pil eşiğini kaldırır; eşik varsa `dirty` işaretler.
    pub fn remove_threshold(&mut self, pct: u8) {
        let before = self.cfg.battery.thresholds.len();
        remove_threshold(&mut self.cfg, pct);
        if self.cfg.battery.thresholds.len() != before {
            self.dirty = true;
        }
    }

    /// Gösterge süresini 500–5000 ms'ye kırparak yazar; değişiklik varsa `dirty` işaretler.
    pub fn set_osd_duration(&mut self, ms: u32) {
        let before = self.cfg.osd.duration_ms;
        set_osd_duration(&mut self.cfg, ms);
        if self.cfg.osd.duration_ms != before {
            self.dirty = true;
        }
    }

    /// DPI göstergesini açar/kapatır; değişiklik varsa `dirty` işaretler.
    pub fn set_osd_enabled(&mut self, enabled: bool) {
        if self.cfg.osd.enabled != enabled {
            self.cfg.osd.enabled = enabled;
            self.dirty = true;
        }
    }

    /// Göstergenin konumunu değiştirir; değişiklik varsa `dirty` işaretler.
    pub fn set_osd_position(&mut self, position: OsdPosition) {
        if self.cfg.osd.position != position {
            self.cfg.osd.position = position;
            self.dirty = true;
        }
    }

    /// Windows açılışında başlatmayı açar/kapatır; değişiklik varsa `dirty` işaretler.
    pub fn set_autostart(&mut self, autostart: bool) {
        if self.cfg.autostart != autostart {
            self.cfg.autostart = autostart;
            self.dirty = true;
        }
    }
}

pub const SWITCH_DELAY_RANGE: (u32, u32) = (300, 10000);
const PROFILE_NAME_MAX: usize = 32;

fn valid_name(cfg: &Config, name: &str, except: Option<&str>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Profil adı boş olamaz".into());
    }
    if name.chars().count() > PROFILE_NAME_MAX {
        return Err(format!(
            "Profil adı en fazla {PROFILE_NAME_MAX} karakter olabilir"
        ));
    }
    if cfg
        .profiles
        .iter()
        .any(|p| p.name == name && except != Some(p.name.as_str()))
    {
        return Err(format!("\"{name}\" adlı bir profil zaten var"));
    }
    Ok(name.to_string())
}

/// Yeni profil: `from` verilirse onun kopyası, yoksa varsayılan değerler (tuş ataması yok,
/// uyku süresi farenin değerinde kalır).
pub fn create_profile(cfg: &mut Config, name: &str, from: Option<&str>) -> Result<(), String> {
    let name = valid_name(cfg, name, None)?;
    let mut p = match from {
        Some(f) => cfg
            .profile(f)
            .cloned()
            .ok_or_else(|| format!("Kopyalanacak profil bulunamadı: {f}"))?,
        None => Profile {
            keys: Vec::new(),
            sleep_s: None,
            ..Profile::default()
        },
    };
    p.name = name;
    cfg.profiles.push(p);
    Ok(())
}

/// Profili yeniden adlandırır; oyun bağları, varsayılan ve sabitlenmiş profil adları birlikte
/// güncellenir.
pub fn rename_profile(cfg: &mut Config, old: &str, new: &str) -> Result<(), String> {
    if cfg.profile(old).is_none() {
        return Err(format!("Profil bulunamadı: {old}"));
    }
    let new = valid_name(cfg, new, Some(old))?;
    if new == old {
        return Ok(());
    }
    for p in cfg.profiles.iter_mut().filter(|p| p.name == old) {
        p.name = new.clone();
    }
    for g in cfg.games.iter_mut().filter(|g| g.profile == old) {
        g.profile = new.clone();
    }
    if cfg.default_profile == old {
        cfg.default_profile = new.clone();
    }
    if cfg.pinned_profile.as_deref() == Some(old) {
        cfg.pinned_profile = Some(new);
    }
    Ok(())
}

/// Profili siler: varsayılan silinemez; ona bağlı oyunlar silinir (sayısı döner), sabitlenmişse
/// sabitleme kalkar.
pub fn delete_profile(cfg: &mut Config, name: &str) -> Result<usize, String> {
    if cfg.profile(name).is_none() {
        return Err(format!("Profil bulunamadı: {name}"));
    }
    if cfg.default_profile == name {
        return Err("Varsayılan profil silinemez; önce başka bir profili varsayılan yapın".into());
    }
    cfg.profiles.retain(|p| p.name != name);
    let before = cfg.games.len();
    cfg.games.retain(|g| g.profile != name);
    if cfg.pinned_profile.as_deref() == Some(name) {
        cfg.pinned_profile = None;
    }
    Ok(before - cfg.games.len())
}

fn file_name(path: &str) -> &str {
    path.trim().rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Oyunu profile bağlar; yalnızca dosya adı saklanır (`C:\Oyun\CS2.exe` → `CS2.exe`). Aynı
/// dosya adı (büyük/küçük harf duyarsız) zaten bağlıysa profili güncellenir.
pub fn bind_game(cfg: &mut Config, exe_path: &str, profile: &str) -> Result<(), String> {
    let exe = file_name(exe_path).trim();
    if exe.is_empty() {
        return Err("Program adı boş olamaz".into());
    }
    if !exe.to_ascii_lowercase().ends_with(".exe") || exe.len() <= 4 {
        return Err("Program adı \".exe\" ile bitmeli (ör. cs2.exe)".into());
    }
    if cfg.profile(profile).is_none() {
        return Err(format!("Profil bulunamadı: {profile}"));
    }
    match cfg
        .games
        .iter_mut()
        .find(|g| file_name(&g.exe).eq_ignore_ascii_case(exe))
    {
        Some(g) => {
            g.exe = exe.to_string();
            g.profile = profile.to_string();
        }
        None => cfg.games.push(GameBinding {
            exe: exe.to_string(),
            profile: profile.to_string(),
        }),
    }
    Ok(())
}

/// Oyun bağını kaldırır (dosya adı büyük/küçük harf duyarsız eşleşir).
pub fn unbind_game(cfg: &mut Config, exe: &str) {
    let name = file_name(exe);
    cfg.games
        .retain(|g| !file_name(&g.exe).eq_ignore_ascii_case(name));
}

/// Pil eşiği ekler: 1–100 aralığında, yinelenemez, en çok `MAX_THRESHOLDS` tane; liste büyükten
/// küçüğe sıralı kalır.
pub fn add_threshold(cfg: &mut Config, pct: u8) -> Result<(), String> {
    if !(1..=100).contains(&pct) {
        return Err(format!("Eşik %{pct} 1–100 aralığında olmalı"));
    }
    if cfg.battery.thresholds.contains(&pct) {
        return Err(format!("%{pct} eşiği zaten var"));
    }
    if cfg.battery.thresholds.len() >= MAX_THRESHOLDS {
        return Err(format!("En fazla {MAX_THRESHOLDS} pil eşiği olabilir"));
    }
    cfg.battery.thresholds.push(pct);
    cfg.battery.thresholds.sort_unstable_by(|a, b| b.cmp(a));
    Ok(())
}

/// Pil eşiğini kaldırır (eşik yoksa dokunmaz).
pub fn remove_threshold(cfg: &mut Config, pct: u8) {
    cfg.battery.thresholds.retain(|&t| t != pct);
}

/// Gösterge süresini 500–5000 ms'ye kırparak yazar.
pub fn set_osd_duration(cfg: &mut Config, ms: u32) {
    cfg.osd.duration_ms = ms.clamp(OSD_DURATION_RANGE.0, OSD_DURATION_RANGE.1);
}

/// Yedek etiketi: `backup-YYYYMMDD-HHMMSS.json` adlı dosyada "13.12.2026 23:19" gibi tarih,
/// diğer adlarda yalnızca dosya adı; yedek yoksa "Henüz yedek alınmadı".
pub fn backup_label(path: Option<&str>) -> String {
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return "Henüz yedek alınmadı".into();
    };
    let name = file_name(path);
    match backup_stamp(name) {
        Some((yil, ay, gun, saat, dakika)) => {
            format!("{gun:02}.{ay:02}.{yil:04} {saat:02}:{dakika:02}")
        }
        None => name.to_string(),
    }
}

/// `backup-YYYYMMDD-HHMMSS.json` adından (yıl, ay, gün, saat, dakika) çıkarır; ad kalıba
/// uymuyorsa `None`.
fn backup_stamp(name: &str) -> Option<(u32, u32, u32, u32, u32)> {
    let rest = name.strip_prefix("backup-")?.strip_suffix(".json")?;
    let (tarih, saat) = rest.split_once('-')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if tarih.len() != 8 || saat.len() != 6 || !digits(tarih) || !digits(saat) {
        return None;
    }
    Some((
        tarih[0..4].parse().ok()?,
        tarih[4..6].parse().ok()?,
        tarih[6..8].parse().ok()?,
        saat[0..2].parse().ok()?,
        saat[2..4].parse().ok()?,
    ))
}

/// Durum şeridi: (ana satır, bağlı mı, hata satırı). Hata satırı yalnızca `last_error` doluyken.
pub fn status_line(r: &Result<StatusData, ClientError>) -> (String, bool, Option<String>) {
    match r {
        Err(e) => (e.to_string(), false, None),
        Ok(st) => {
            let err = st.last_error.clone().filter(|e| !e.is_empty());
            if st.driver_conflict {
                return (
                    "Orijinal sürücü çalışıyor — yazma durduruldu".into(),
                    false,
                    err,
                );
            }
            if !st.connected {
                return ("Bağlı değil".into(), false, err);
            }
            if !st.mouse_awake {
                return ("Fare uyuyor".into(), true, err);
            }
            let mut t = String::from("Bağlı");
            if let Some(b) = st.battery {
                t.push_str(&format!(" · Pil %{b}"));
            }
            t.push_str(&format!(" · Profil: {}", st.active_profile));
            (t, true, err)
        }
    }
}

fn default_selection(cfg: &Config) -> String {
    if cfg.profile(&cfg.default_profile).is_some() {
        cfg.default_profile.clone()
    } else {
        cfg.profiles
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }
}

/// Sona yeni kademe ekler: son kademe + 400, 42000'e kırpılır (en fazla 8 kademe).
pub fn add_stage(p: &mut Profile) -> Result<(), String> {
    if p.dpi_stages.len() >= MAX_STAGES {
        return Err(format!("En fazla {MAX_STAGES} DPI kademesi olabilir"));
    }
    let last = p.dpi_stages.last().copied().unwrap_or(800);
    p.dpi_stages.push(round_dpi(last + NEW_STAGE_STEP));
    Ok(())
}

/// `i`. kademeyi siler (en az 1 kademe kalır); etkin kademe geçerli kalır: silinen etkinden
/// önceyse bir azalır, sondaysa son kademeye çekilir.
pub fn remove_stage(p: &mut Profile, i: usize) -> Result<(), String> {
    if i >= p.dpi_stages.len() {
        return Err("Böyle bir kademe yok".into());
    }
    if p.dpi_stages.len() <= 1 {
        return Err("En az bir DPI kademesi kalmalı".into());
    }
    p.dpi_stages.remove(i);
    let active = usize::from(p.active_stage);
    let fixed = if i < active { active - 1 } else { active };
    p.active_stage = fixed.min(p.dpi_stages.len() - 1) as u8;
    Ok(())
}

/// `i`. kademeyi 50'nin katına yuvarlayıp 50..=42000'e kırparak yazar; dizin dışıysa dokunmaz.
pub fn set_stage(p: &mut Profile, i: usize, dpi: u32) {
    if let Some(s) = p.dpi_stages.get_mut(i) {
        *s = round_dpi(dpi);
    }
}

fn round_dpi(v: u32) -> u32 {
    ((v.saturating_add(24) / 50) * 50).clamp(DPI_MIN, DPI_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prof(stages: &[u32], active: u8) -> Profile {
        Profile {
            dpi_stages: stages.to_vec(),
            active_stage: active,
            ..Profile::default()
        }
    }

    #[test]
    fn add_stage_caps_at_eight() {
        let mut p = prof(&[800], 0);
        for _ in 0..7 {
            add_stage(&mut p).unwrap();
        }
        assert_eq!(
            p.dpi_stages,
            vec![800, 1200, 1600, 2000, 2400, 2800, 3200, 3600]
        );
        assert!(add_stage(&mut p).is_err());
        assert_eq!(p.dpi_stages.len(), 8);
        // Üst sınıra kırpılır.
        let mut q = prof(&[42000], 0);
        add_stage(&mut q).unwrap();
        assert_eq!(q.dpi_stages, vec![42000, 42000]);
    }

    #[test]
    fn remove_stage_keeps_active_valid() {
        let mut p = prof(&[400, 800, 1600], 2);
        remove_stage(&mut p, 2).unwrap();
        assert_eq!((p.dpi_stages.clone(), p.active_stage), (vec![400, 800], 1));
        remove_stage(&mut p, 0).unwrap();
        assert_eq!((p.dpi_stages.clone(), p.active_stage), (vec![800], 0));
        assert!(remove_stage(&mut p, 0).is_err(), "son kademe silinemez");
        assert!(remove_stage(&mut p, 5).is_err());
        let mut q = prof(&[400, 800, 1600], 1);
        remove_stage(&mut q, 1).unwrap();
        assert_eq!((q.dpi_stages, q.active_stage), (vec![400, 1600], 1));
    }

    #[test]
    fn set_stage_rounds_and_clamps() {
        let mut p = prof(&[800, 1600], 0);
        set_stage(&mut p, 0, 1234);
        set_stage(&mut p, 1, 99999);
        assert_eq!(p.dpi_stages, vec![1250, 42000]);
        set_stage(&mut p, 0, 0);
        assert_eq!(p.dpi_stages[0], 50);
        set_stage(&mut p, 9, 800);
        assert_eq!(p.dpi_stages.len(), 2);
    }

    #[test]
    fn status_line_cases() {
        let st = |f: &dyn Fn(&mut StatusData)| {
            let mut s = StatusData {
                connected: true,
                mouse_awake: true,
                battery: Some(80),
                active_profile: "CS2".into(),
                ..Default::default()
            };
            f(&mut s);
            status_line(&Ok(s))
        };
        assert_eq!(
            st(&|_| {}),
            ("Bağlı · Pil %80 · Profil: CS2".into(), true, None)
        );
        assert_eq!(st(&|s| s.battery = None).0, "Bağlı · Profil: CS2");
        assert_eq!(st(&|s| s.mouse_awake = false).0, "Fare uyuyor");
        assert_eq!(st(&|s| s.connected = false).0, "Bağlı değil");
        let c = st(&|s| {
            s.connected = false;
            s.driver_conflict = true;
            s.last_error = Some("x".into());
        });
        assert_eq!(c.0, "Orijinal sürücü çalışıyor — yazma durduruldu");
        assert_eq!(c.2.as_deref(), Some("x"));
        assert_eq!(
            status_line(&Err(ClientError::NoServer)),
            ("Arka plan çalışmıyor".into(), false, None)
        );
    }

    #[test]
    fn edit_state_selection_dirty_and_revert() {
        let cfg = Config {
            default_profile: "Oyun".into(),
            profiles: vec![
                Profile::default(),
                Profile {
                    name: "Oyun".into(),
                    ..Profile::default()
                },
            ],
            ..Config::default()
        };
        let mut st = EditState::new(cfg);
        assert_eq!(st.selected, "Oyun");
        assert!(!st.dirty);
        st.edit(|p| p.debounce_ms = 9).unwrap();
        assert!(st.dirty);
        assert_eq!(st.profile().unwrap().debounce_ms, 9);
        st.revert();
        assert!(!st.dirty);
        assert_eq!(st.profile().unwrap().debounce_ms, 4);
        // Kaydedilen config'te seçili profil yoksa varsayılana düşer.
        let mut c2 = st.cfg.clone();
        c2.profiles.retain(|p| p.name != "Oyun");
        c2.default_profile = "Varsayılan".into();
        let sent = st.cfg.clone();
        st.apply_saved(&sent, c2);
        assert_eq!(st.selected, "Varsayılan");
    }

    fn cfg3() -> Config {
        let p = |n: &str| Profile {
            name: n.into(),
            ..Profile::default()
        };
        Config {
            default_profile: "Varsayılan".into(),
            pinned_profile: Some("Oyun".into()),
            profiles: vec![p("Varsayılan"), p("Oyun"), p("Ofis")],
            games: vec![
                GameBinding {
                    exe: "cs2.exe".into(),
                    profile: "Oyun".into(),
                },
                GameBinding {
                    exe: "word.exe".into(),
                    profile: "Ofis".into(),
                },
            ],
            ..Config::default()
        }
    }

    #[test]
    fn rename_updates_games_default_and_pin() {
        let mut c = cfg3();
        rename_profile(&mut c, "Oyun", "FPS").unwrap();
        assert!(c.profile("FPS").is_some() && c.profile("Oyun").is_none());
        assert_eq!(c.games[0].profile, "FPS");
        assert_eq!(c.games[1].profile, "Ofis");
        assert_eq!(c.pinned_profile.as_deref(), Some("FPS"));
        rename_profile(&mut c, "Varsayılan", "Ana").unwrap();
        assert_eq!(c.default_profile, "Ana");
        assert!(rename_profile(&mut c, "Ana", "Ofis").is_err());
        assert!(rename_profile(&mut c, "Ana", "  ").is_err());
        assert!(rename_profile(&mut c, "Yok", "X").is_err());
        // Aynı ada (boşluk kırpılarak) yeniden adlandırma zararsızdır.
        rename_profile(&mut c, "Ana", " Ana ").unwrap();
        assert_eq!(c.default_profile, "Ana");
    }

    #[test]
    fn delete_default_refused() {
        let mut c = cfg3();
        let before = c.clone();
        assert!(delete_profile(&mut c, "Varsayılan").is_err());
        assert_eq!(c, before);
        assert!(delete_profile(&mut c, "Yok").is_err());
    }

    #[test]
    fn delete_removes_bound_games_and_pin() {
        let mut c = cfg3();
        assert_eq!(delete_profile(&mut c, "Oyun").unwrap(), 1);
        assert!(c.profile("Oyun").is_none());
        assert_eq!(c.games.len(), 1);
        assert_eq!(c.games[0].exe, "word.exe");
        assert_eq!(c.pinned_profile, None);
        assert_eq!(delete_profile(&mut c, "Ofis").unwrap(), 1);
        assert!(c.games.is_empty());
    }

    #[test]
    fn create_rejects_duplicate_and_empty() {
        let mut c = cfg3();
        assert!(create_profile(&mut c, "", None).is_err());
        assert!(create_profile(&mut c, "   ", None).is_err());
        assert!(create_profile(&mut c, "Oyun", None).is_err());
        assert!(create_profile(&mut c, &"a".repeat(33), None).is_err());
        assert!(create_profile(&mut c, "Yeni", Some("Yok")).is_err());
        assert_eq!(c.profiles.len(), 3);
        // Boş yeni profil: varsayılan değerler, tuş ataması yok, uyku süresi farenin değerinde.
        create_profile(&mut c, " Yeni ", None).unwrap();
        let p = c.profile("Yeni").unwrap();
        assert!(p.keys.is_empty() && p.sleep_s.is_none());
        // Kopya: ayarlar taşınır.
        c.profiles[1].dpi_stages = vec![400, 800];
        c.profiles[1].keys = vec!["01 00 F0 00".into(); 6];
        c.profiles[1].sleep_s = Some(60);
        create_profile(&mut c, "Kopya", Some("Oyun")).unwrap();
        let k = c.profile("Kopya").unwrap();
        assert_eq!(k.dpi_stages, vec![400, 800]);
        assert_eq!(k.keys.len(), 6);
        assert_eq!(k.sleep_s, Some(60));
    }

    #[test]
    fn bind_game_stores_file_name_case_insensitive() {
        let mut c = cfg3();
        bind_game(&mut c, r"C:\Oyunlar\Valorant.exe", "Oyun").unwrap();
        assert_eq!(c.games.last().unwrap().exe, "Valorant.exe");
        // Aynı dosya adı (farklı harf, farklı yol) yeni giriş açmaz, profili günceller.
        bind_game(&mut c, "D:/x/VALORANT.EXE", "Ofis").unwrap();
        assert_eq!(c.games.len(), 3);
        assert_eq!(c.games[2].exe, "VALORANT.EXE");
        assert_eq!(c.games[2].profile, "Ofis");
        assert!(bind_game(&mut c, "readme.txt", "Oyun").is_err());
        assert!(bind_game(&mut c, "", "Oyun").is_err());
        assert!(bind_game(&mut c, "a.exe", "Yok").is_err());
        unbind_game(&mut c, "valorant.exe");
        assert_eq!(c.games.len(), 2);
        unbind_game(&mut c, "yok.exe");
        assert_eq!(c.games.len(), 2);
    }

    #[test]
    fn edit_state_selection_follows_rename_and_delete() {
        let mut st = EditState::new(cfg3());
        st.selected = "Oyun".into();
        st.rename_profile("Oyun", "FPS").unwrap();
        assert_eq!(st.selected, "FPS");
        assert!(st.dirty && st.profile().is_some());
        st.delete_profile("FPS").unwrap();
        assert_eq!(st.selected, "Varsayılan");
        st.create_profile("Yeni", Some("Ofis")).unwrap();
        assert_eq!(st.selected, "Yeni");
        // Başka bir profilin silinmesi seçimi bozmaz.
        st.delete_profile("Ofis").unwrap();
        assert_eq!(st.selected, "Yeni");
        // Başarısız işlem durumu kirletmez.
        let mut s2 = EditState::new(cfg3());
        assert!(s2.delete_profile("Varsayılan").is_err());
        assert!(!s2.dirty);
        s2.set_switch_delay(5);
        assert_eq!(s2.cfg.switch_delay_ms, 300);
        assert!(s2.dirty);
    }

    #[test]
    fn threshold_add_sorts_and_rejects_duplicates_and_range() {
        let mut c = Config::default();
        c.battery.thresholds.clear();
        add_threshold(&mut c, 20).unwrap();
        add_threshold(&mut c, 5).unwrap();
        add_threshold(&mut c, 50).unwrap();
        assert_eq!(c.battery.thresholds, vec![50, 20, 5]);
        assert!(add_threshold(&mut c, 20).is_err(), "yinelenen eşik");
        assert!(add_threshold(&mut c, 0).is_err(), "alt sınır dışı");
        assert!(add_threshold(&mut c, 101).is_err(), "üst sınır dışı");
        assert_eq!(c.battery.thresholds, vec![50, 20, 5]);
        // `EditState` sarmalayıcısı başarıda `dirty` yapar, hatada dokunmaz.
        let mut st = EditState::new(c);
        assert!(!st.dirty);
        assert!(st.add_threshold(20).is_err());
        assert!(!st.dirty);
        st.add_threshold(30).unwrap();
        assert!(st.dirty);
        assert_eq!(st.cfg.battery.thresholds, vec![50, 30, 20, 5]);
        st.remove_threshold(30);
        assert_eq!(st.cfg.battery.thresholds, vec![50, 20, 5]);
    }

    #[test]
    fn threshold_max_four() {
        let mut c = Config::default();
        c.battery.thresholds.clear();
        for pct in [10, 20, 30, 40] {
            add_threshold(&mut c, pct).unwrap();
        }
        let err = add_threshold(&mut c, 50).unwrap_err();
        assert!(err.contains('4'), "{err}");
        assert_eq!(c.battery.thresholds, vec![40, 30, 20, 10]);
        // Kaldırınca yer açılır; olmayan eşiğin kaldırılması zararsızdır.
        remove_threshold(&mut c, 30);
        assert_eq!(c.battery.thresholds, vec![40, 20, 10]);
        remove_threshold(&mut c, 30);
        assert_eq!(c.battery.thresholds, vec![40, 20, 10]);
        add_threshold(&mut c, 50).unwrap();
        assert_eq!(c.battery.thresholds, vec![50, 40, 20, 10]);
    }

    #[test]
    fn osd_duration_clamped() {
        let mut c = Config::default();
        set_osd_duration(&mut c, 100);
        assert_eq!(c.osd.duration_ms, 500);
        set_osd_duration(&mut c, 90_000);
        assert_eq!(c.osd.duration_ms, 5000);
        set_osd_duration(&mut c, 1700);
        assert_eq!(c.osd.duration_ms, 1700);
        let mut st = EditState::new(c);
        assert!(!st.dirty);
        st.set_osd_duration(1700);
        assert!(!st.dirty, "aynı değer `dirty` yapmaz");
        st.set_osd_duration(2500);
        assert!(st.dirty);
    }

    #[test]
    fn backup_label_formats_date_and_handles_none() {
        assert_eq!(backup_label(None), "Henüz yedek alınmadı");
        assert_eq!(backup_label(Some("  ")), "Henüz yedek alınmadı");
        assert_eq!(
            backup_label(Some(
                r"C:\Users\kullanici\AppData\Roaming\ApexPanel\backup-20261213-231900.json"
            )),
            "13.12.2026 23:19"
        );
        assert_eq!(
            backup_label(Some("D:/yedekler/backup-20260101-000000.json")),
            "01.01.2026 00:00"
        );
        // Kalıba uymayan ad yalnızca dosya adı olarak gösterilir.
        assert_eq!(
            backup_label(Some(r"C:\yedekler\eski-yedek.json")),
            "eski-yedek.json"
        );
        assert_eq!(
            backup_label(Some(r"C:\yedekler\backup-2026-1213.json")),
            "backup-2026-1213.json"
        );
    }

    #[test]
    fn sync_saved_replaces_only_when_clean_and_changed() {
        let mut st = EditState::new(cfg3());
        st.selected = "Oyun".into();
        let mut fresh = cfg3();
        fresh.pinned_profile = None;
        assert!(st.sync_saved(fresh.clone()));
        assert_eq!(st.cfg.pinned_profile, None);
        assert_eq!(st.selected, "Oyun", "seçim korunur");
        assert!(!st.dirty);
        // Aynı içerik: değişiklik yok.
        assert!(!st.sync_saved(fresh.clone()));
        // Düzenleme varsa yerel kopya korunur.
        st.edit(|p| p.debounce_ms = 9);
        let mut other = fresh;
        other.autostart = true;
        assert!(!st.sync_saved(other));
        assert_eq!(st.cfg.profile("Oyun").unwrap().debounce_ms, 9);
        assert!(st.dirty);
        // Boş profil listesi sonradan dolar.
        let mut st = EditState::new(Config::default());
        assert!(st.cfg.profiles.is_empty());
        assert!(st.sync_saved(cfg3()));
        assert_eq!(st.profile_names().len(), 3);
        assert_eq!(st.selected, "Varsayılan");
    }

    #[test]
    fn pin_response_ignored_when_target_gone_or_dirty() {
        // Temiz: yerel ve kaydedilmiş kopya güncellenir.
        let mut st = EditState::new(cfg3());
        st.apply_pin(Some("Ofis".into()));
        assert_eq!(st.cfg.pinned_profile.as_deref(), Some("Ofis"));
        assert_eq!(st.saved.pinned_profile.as_deref(), Some("Ofis"));
        assert!(!st.dirty);
        st.apply_pin(None);
        assert_eq!(st.cfg.pinned_profile, None);
        // İstek sürerken hedef yeniden adlandırıldı: bozuk sabit profil oluşmaz.
        let mut st = EditState::new(cfg3());
        st.rename_profile("Ofis", "Is").unwrap();
        st.apply_pin(Some("Ofis".into()));
        assert_eq!(st.cfg.pinned_profile.as_deref(), Some("Oyun"));
        assert!(st.cfg.profile("Ofis").is_none());
        // Düzenleme varsa yerel kopyaya dokunulmaz.
        let mut st = EditState::new(cfg3());
        st.edit(|p| p.debounce_ms = 7);
        st.apply_pin(Some("Ofis".into()));
        assert_eq!(st.cfg.pinned_profile.as_deref(), Some("Oyun"));
        assert_eq!(st.saved.pinned_profile.as_deref(), Some("Ofis"));
    }

    #[test]
    fn edit_profile_targets_named_profile_only() {
        let mut st = EditState::new(cfg3());
        st.selected = "Ofis".into();
        assert_eq!(st.edit_profile("Oyun", |p| p.debounce_ms = 8), Some(()));
        assert_eq!(st.cfg.profile("Oyun").unwrap().debounce_ms, 8);
        assert_ne!(st.cfg.profile("Ofis").unwrap().debounce_ms, 8);
        assert!(st.dirty);
        let mut st = EditState::new(cfg3());
        assert_eq!(st.edit_profile("Yok", |p| p.debounce_ms = 8), None);
        assert!(!st.dirty, "olmayan profil dirty yapmaz");
    }
}
