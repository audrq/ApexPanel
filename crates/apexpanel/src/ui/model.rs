//! Ayar penceresinin düzenleme durumu (Slint'siz, birim testli): yerel `Config` kopyası, düzenlenen
//! profil ve "kaydedilmedi" bayrağı; DPI kademesi düzenleme yardımcıları.

use super::client::ClientError;
use crate::config::{Config, Profile, MAX_STAGES};
use crate::ipc::StatusData;

const DPI_MIN: u32 = 50;
const DPI_MAX: u32 = 42000;
const NEW_STAGE_STEP: u32 = 400;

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

    /// Seçili profili değiştirir ve `dirty` işaretler; profil yoksa `false`.
    pub fn edit<R>(&mut self, f: impl FnOnce(&mut Profile) -> R) -> Option<R> {
        let sel = self.selected.clone();
        let p = self.cfg.profiles.iter_mut().find(|p| p.name == sel)?;
        let r = f(p);
        self.dirty = true;
        Some(r)
    }

    pub fn profile_names(&self) -> Vec<String> {
        self.cfg.profiles.iter().map(|p| p.name.clone()).collect()
    }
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
}
