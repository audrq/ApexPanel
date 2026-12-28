//! Ayar penceresinin düzenleme durumu (Slint'siz, birim testli): yerel `Config` kopyası, düzenlenen
//! profil ve "kaydedilmedi" bayrağı; DPI kademesi düzenleme yardımcıları.

use crate::config::{Config, GameBinding, OsdPosition, Profile, ScreenCfg, MAX_STAGES};
use crate::logic::screen_policy::MIN_AUTO_MINUTES;
pub(super) use apex_proto::{enabled_stage_count, round_dpi, DPI_MAX, DPI_MIN};
use apex_screen::{Design, Widget, WidgetKind};

const NEW_STAGE_STEP: u32 = 400;
/// Pil eşiği sayısı üst sınırı.
pub const MAX_THRESHOLDS: usize = 4;
pub(super) const OSD_DURATION_RANGE: (u32, u32) = (500, 5000);
pub(super) const WIDGET_SIZE_RANGE: (i32, i32) = (8, 96);

/// Pencerenin düzenlediği durum. Sayfalar `cfg` üzerinde değişiklik yapar ve `dirty` işaretler;
/// Kayıt cevabı `apply_auto_saved` ya da `apply_saved` ile işlenir, "Geri al" `revert` çağırır.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditState {
    pub cfg: Config,
    /// Düzenlenen profilin adı (`cfg.profiles` içinde yoksa hiçbir profil seçili sayılmaz).
    pub selected: String,
    pub dirty: bool,
    /// Son alınan (kaydedilmiş) config; "Geri al" buna döner.
    pub saved: Config,
    /// "Ekran" sayfasında seçili öğe (resim tasarımının `widgets` sırası).
    pub screen_widget: Option<usize>,
}

impl EditState {
    pub fn new(cfg: Config) -> Self {
        let selected = default_selection(&cfg);
        EditState {
            saved: cfg.clone(),
            cfg,
            selected,
            dirty: false,
            screen_widget: None,
        }
    }

    /// Kayıt uçuşundayken arka planın içe aktardığı ilk profili yerel boş duruma kopyalar.
    fn adopt_concurrent_profiles(&mut self, returned: &Config) {
        if self.cfg.profiles.is_empty() && !returned.profiles.is_empty() {
            self.cfg.profiles = returned.profiles.clone();
            self.cfg.default_profile = returned.default_profile.clone();
            if self.cfg.pinned_profile.is_none() {
                self.cfg.pinned_profile = returned.pinned_profile.clone();
            }
            self.selected = default_selection(&self.cfg);
        }
    }

    /// `set_config` cevabı (seçim mümkünse korunur): gönderilen kopya hâlâ yereldekiyle aynıysa hub'ın döndürdüğü (doğrulanmış)
    /// config yerine geçer; kullanıcı bu arada düzenlemişse düzenleme korunur, `dirty` kalır.
    pub fn apply_saved(&mut self, sent: &Config, returned: Config) {
        if self.cfg == *sent {
            self.reload(returned);
        } else {
            self.adopt_concurrent_profiles(&returned);
            self.saved = returned;
            self.dirty = self.cfg != self.saved;
        }
    }

    /// Kendiliğinden kaydedilecek config; kaydedilecek değişiklik yoksa `None`. Ekran bölümü
    /// kaydedilmiş hâlinde kalır: stand ekranına giden içerik yalnızca düğmeyle kaydedilir.
    pub fn auto_save_config(&self) -> Option<Config> {
        let c = Config {
            screen: self.saved.screen.clone(),
            ..self.cfg.clone()
        };
        (c != self.saved).then_some(c)
    }

    /// Kendiliğinden kaydın cevabı: ekran düzenlemesi ve bu arada yapılan düzenlemeler korunur.
    pub fn apply_auto_saved(&mut self, sent: &Config, returned: Config) {
        let screen = (self.cfg.screen != self.saved.screen).then(|| self.cfg.screen.clone());
        let unchanged = Config {
            screen: sent.screen.clone(),
            ..self.cfg.clone()
        } == *sent;
        if unchanged {
            self.reload(returned);
        } else {
            self.adopt_concurrent_profiles(&returned);
            self.cfg.backup_path = returned.backup_path.clone();
            self.cfg.screen = returned.screen.clone();
            self.saved = returned;
        }
        if let Some(screen) = screen {
            self.cfg.screen = screen;
        }
        self.dirty = self.cfg != self.saved;
    }

    /// Pencere kapanırken gönderilmesi gereken config. `inflight`: cevabı henüz gelmemiş kayıt;
    /// onun ekran bölümü ezilmez ve aynı içerik ikinci kez gönderilmez. Karşılaştırma `inflight`
    /// iledir: kaydedilmiş değere geri alınan bir düzenleme de gönderilmelidir.
    pub fn flush_config(&self, inflight: Option<&Config>) -> Option<Config> {
        let Some(f) = inflight else {
            return self.auto_save_config();
        };
        let c = Config {
            screen: f.screen.clone(),
            ..self.cfg.clone()
        };
        (c != *f).then_some(c)
    }

    /// `sent` kaydında yer almayan, kendiliğinden kaydedilecek bir düzenleme var mı? Ekran
    /// farkı sayılmaz: o düğmeyi bekler.
    pub fn has_unsent(&self, sent: &Config) -> bool {
        self.auto_save_config().is_some_and(|mut c| {
            c.screen = sent.screen.clone();
            c != *sent
        })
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

    /// Hiç profil yokken fareden elle okunan ilk profili YEREL olarak ekler ve seçer;
    /// `default_profile` boş bırakılır ki arka plan otomatik `ApplyProfile` ile farenin o anki
    /// donanım yuvasını (ör. yuva 1..7) ezmesin ya da yuva 0'a çekmesin.
    pub fn import_first_profile(&mut self, mut p: Profile) -> String {
        let name = if self.cfg.default_profile.trim().is_empty()
            || crate::i18n::is_builtin_default_name(&self.cfg.default_profile)
        {
            crate::i18n::default_profile_name().to_string()
        } else {
            self.cfg.default_profile.trim().to_string()
        };
        self.cfg.default_profile.clear();
        p.name = name.clone();
        self.cfg.profiles.push(p);
        self.selected = name.clone();
        self.dirty = true;
        name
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

    /// Windows açılışında başlatmayı açar/kapatır (`autostart_silent` korunur); değişiklik varsa `dirty` işaretler.
    pub fn set_autostart(&mut self, autostart: bool) {
        if self.cfg.autostart != autostart {
            self.cfg.autostart = autostart;
            self.dirty = true;
        }
    }

    /// Sessiz başlatmayı açar/kapatır; değişiklik varsa `dirty` işaretler.
    pub fn set_autostart_silent(&mut self, silent: bool) {
        if self.cfg.autostart_silent != silent {
            self.cfg.autostart_silent = silent;
            self.dirty = true;
        }
    }

    /// Arayüz dilini değiştirir; değişiklik varsa `dirty` işaretler.
    pub fn set_language(&mut self, language: crate::i18n::LanguagePref) {
        if self.cfg.language != language {
            self.cfg.language = language;
            self.dirty = true;
        }
    }
}

/// "Resim" ya da "Resim N".
fn is_picture_name(name: &str) -> bool {
    name == "Resim"
        || name
            .strip_prefix("Resim ")
            .is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Sürüklenen parçacığın ekranda kalması gereken en küçük parçası (piksel).
const KEEP_VISIBLE: i32 = 4;
/// Boyutlandırma tutamacının yakalama yarıçapı (ekran pikseli).
const HANDLE: i32 = 4;
pub const AUTO_MINUTES_RANGE: (u32, u32) = (MIN_AUTO_MINUTES, 24 * 60);

/// Tuvalde süren sürükleme; alanlar basıldığı andaki değerlerdir.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    Move { x: i16, y: i16, w: u16, h: u16 },
    Resize { size: u8, bar: bool },
}

/// "Ekran" sayfasının düzenlemeleri.
impl EditState {
    /// Ekran sayfasının tasarımı: "Resim" (config'teki öteki tasarımlar gösterilmez, silinmez).
    pub fn picture_index(&self) -> Option<usize> {
        let mut designs = self.cfg.screen.designs.iter();
        designs.position(|d| is_picture_name(&d.name))
    }

    pub fn design(&self) -> Option<&Design> {
        self.picture_index().map(|i| &self.cfg.screen.designs[i])
    }

    /// Resim tasarımının dizini; yoksa düz arka planla oluşturulur.
    pub fn picture_design(&mut self) -> usize {
        if let Some(i) = self.picture_index() {
            return i;
        }
        self.cfg.screen.designs.push(Design {
            name: "Resim".into(),
            widgets: Vec::new(),
            ..Design::default()
        });
        self.dirty = true;
        self.cfg.screen.designs.len() - 1
    }

    /// Kendiliğinden güncellemeyi `slot` yuvasındaki resim tasarımına bağlar ya da kapatır.
    pub fn set_auto(&mut self, on: bool, slot: u8) {
        let name = self.design().map(|d| d.name.clone());
        self.edit_screen(|c| {
            c.auto_design = name.filter(|_| on);
            c.auto_layer = slot;
        });
    }

    /// Açıksa kendiliğinden güncelleme seçilen yuvayı izler.
    pub fn move_auto(&mut self, slot: u8) {
        if self.cfg.screen.auto_design.is_some() && self.picture_index().is_some() {
            self.set_auto(true, slot);
        }
    }

    /// Seçili parçacık (dizin hâlâ geçerliyse).
    pub fn widget(&self) -> Option<(usize, &Widget)> {
        let i = self.screen_widget?;
        Some((i, self.design()?.widgets.get(i)?))
    }

    /// Seçili tasarımı değiştirir; içerik gerçekten değiştiyse `dirty` işaretler.
    pub fn edit_design(&mut self, f: impl FnOnce(&mut Design)) {
        let Some(i) = self.picture_index() else {
            return;
        };
        let d = &mut self.cfg.screen.designs[i];
        let old = d.clone();
        f(d);
        self.dirty |= *d != old;
    }

    pub fn edit_widget(&mut self, f: impl FnOnce(&mut Widget)) {
        let Some(i) = self.screen_widget else { return };
        self.edit_design(|d| {
            if let Some(w) = d.widgets.get_mut(i) {
                f(w);
            }
        });
    }

    /// Bilgi çipine tıklandı: eklenmemişse ekler ve seçer; eklenmişse yalnız seçer.
    pub fn chip_clicked(&mut self, kind: WidgetKind, text: String) {
        if let Some(i) = self
            .design()
            .and_then(|d| d.widgets.iter().position(|w| w.kind == kind))
        {
            self.screen_widget = Some(i);
        } else {
            self.add_widget(kind, text);
        }
    }

    /// Verilen türdeki öğeyi (varsa eski kopyalarıyla) kaldırır; seçiliyse seçim kalkar.
    pub fn remove_widget_kind(&mut self, kind: WidgetKind) {
        let next_sel = self.widget().and_then(|(sel, w)| {
            if w.kind == kind {
                return None;
            }
            let before = self
                .design()?
                .widgets
                .iter()
                .take(sel)
                .filter(|x| x.kind == kind)
                .count();
            Some(sel - before)
        });
        self.edit_design(|d| d.widgets.retain(|w| w.kind != kind));
        self.screen_widget = next_sel;
    }

    /// Seçili öğeyi verilen ekran koordinatına yerleştirir.
    pub fn place_widget(&mut self, x: i16, y: i16) {
        self.edit_widget(|w| {
            w.x = x;
            w.y = y;
        });
    }

    /// Seçili öğeyi (`dx`, `dy`) ekran pikseli oynatır; sürüklemeyle aynı görünürlük sınırını korur.
    pub fn nudge_widget(&mut self, dx: i32, dy: i32, w: u16, h: u16) {
        let Some((_, wg)) = self.widget() else { return };
        let drag = Drag::Move {
            x: wg.x,
            y: wg.y,
            w,
            h,
        };
        self.screen_drag(drag, dx, dy);
    }

    pub fn has_widget(&self, kind: WidgetKind) -> bool {
        self.design()
            .is_some_and(|d| d.widgets.iter().any(|w| w.kind == kind))
    }

    fn add_widget(&mut self, kind: WidgetKind, text: String) {
        // Üst üste binmesin diye her türün kendi satırı var.
        let y = match kind {
            WidgetKind::BatteryPercent => 4,
            WidgetKind::BatteryBar => 26,
            WidgetKind::Dpi => 46,
            WidgetKind::Profile => 66,
            WidgetKind::Date => 86,
            _ => 106,
        };
        let size = if kind == WidgetKind::Image { 48 } else { 20 };
        let mut added = None;
        self.picture_design();
        self.edit_design(|d| {
            d.widgets.push(Widget {
                kind,
                x: 16,
                y,
                size,
                text,
                ..Widget::default()
            });
            added = Some(d.widgets.len() - 1);
        });
        if added.is_some() {
            self.screen_widget = added;
        }
    }

    pub fn delete_widget(&mut self) {
        let Some((i, _)) = self.widget() else { return };
        self.edit_design(|d| {
            d.widgets.remove(i);
        });
        self.screen_widget = None;
    }

    /// Tuvalde (ekran pikseli) basıldı: seçili parçacığın sağ alt tutamacı, sonra en üstteki
    /// parçacık. `bounds` parçacık sırasıyla (x, y, genişlik, yükseklik).
    pub fn screen_press(
        &mut self,
        px: i32,
        py: i32,
        bounds: &[(i16, i16, u16, u16)],
    ) -> Option<Drag> {
        // Boş metin de tutulabilsin diye en az 8 piksel.
        let rect = |&(x, y, w, h): &(i16, i16, u16, u16)| {
            let (x, y) = (i32::from(x), i32::from(y));
            (x, y, x + i32::from(w).max(8), y + i32::from(h).max(1))
        };
        if let Some((i, w)) = self.widget() {
            if let Some(b) = bounds.get(i) {
                let (_, _, r, bt) = rect(b);
                if (px - r).abs() <= HANDLE && (py - bt).abs() <= HANDLE {
                    return Some(Drag::Resize {
                        size: w.size.clamp(8, 96),
                        bar: w.kind == WidgetKind::BatteryBar,
                    });
                }
            }
        }
        let hit = bounds.iter().rposition(|b| {
            let (l, t, r, bt) = rect(b);
            (l..r).contains(&px) && (t..bt).contains(&py)
        });
        self.screen_widget = hit;
        hit.map(|i| {
            let (x, y, w, h) = bounds[i];
            Drag::Move { x, y, w, h }
        })
    }

    /// Basıldığı noktadan (`dx`, `dy`) ekran pikseli sürüklendi.
    pub fn screen_drag(&mut self, drag: Drag, dx: i32, dy: i32) {
        match drag {
            Drag::Move { x, y, w, h } => {
                let place = |start: i16, delta: i32, len: u16| {
                    let low = KEEP_VISIBLE - i32::from(len).max(KEEP_VISIBLE);
                    (i32::from(start) + delta).clamp(low, 128 - KEEP_VISIBLE) as i16
                };
                self.edit_widget(|wg| {
                    wg.x = place(x, dx, w);
                    wg.y = place(y, dy, h);
                });
            }
            Drag::Resize { size, bar } => {
                // Pil çubuğunun yüksekliği boyutun yarısıdır.
                let delta = if bar { dy * 2 } else { dy };
                self.edit_widget(|w| w.size = (i32::from(size) + delta).clamp(8, 96) as u8);
            }
        }
    }

    pub fn edit_screen(&mut self, f: impl FnOnce(&mut ScreenCfg)) {
        let old = self.cfg.screen.clone();
        f(&mut self.cfg.screen);
        let m = &mut self.cfg.screen.auto_min_minutes;
        *m = (*m).clamp(AUTO_MINUTES_RANGE.0, AUTO_MINUTES_RANGE.1);
        self.dirty |= self.cfg.screen != old;
    }

    /// Gönderimden önce kaydedilmesi gereken ekran değişikliği var mı.
    pub fn screen_unsaved(&self) -> bool {
        self.cfg.screen != self.saved.screen
    }

    /// Yalnızca ekran bölümünü kaydeden config: diğer sayfaların bekleyen düzenlemeleri gitmez.
    pub fn screen_save_config(&self) -> Config {
        Config {
            screen: self.cfg.screen.clone(),
            ..self.saved.clone()
        }
    }

    /// `screen_save_config` kaydının cevabı: hub resim yollarını kopyaya çevirmiş olabilir.
    pub fn apply_screen_saved(&mut self, sent: &ScreenCfg, returned: Config) {
        let others = Config {
            screen: self.saved.screen.clone(),
            ..self.cfg.clone()
        };
        let current = self.cfg.screen == *sent;
        if current && others == self.saved {
            self.reload(returned);
            return;
        }
        if current {
            self.cfg.screen = returned.screen.clone();
        }
        self.adopt_concurrent_profiles(&returned);
        self.cfg.backup_path = returned.backup_path.clone();
        self.saved = returned;
        self.dirty = self.cfg != self.saved;
    }
}

pub const SWITCH_DELAY_RANGE: (u32, u32) = (300, 10000);
const PROFILE_NAME_MAX: usize = 32;

fn valid_name(cfg: &Config, name: &str, except: Option<&str>) -> Result<String, String> {
    use crate::i18n::{locale, pick, Locale};
    let name = name.trim();
    if name.is_empty() {
        return Err(pick(
            "Profile name cannot be empty",
            "配置名称不能为空",
            "Profil adı boş olamaz",
        )
        .into());
    }
    if name.chars().count() > PROFILE_NAME_MAX {
        return Err(match locale() {
            Locale::En => format!("Profile name can be at most {PROFILE_NAME_MAX} characters"),
            Locale::ZhCn => format!("配置名称不能超过 {PROFILE_NAME_MAX} 个字符"),
            Locale::Tr => format!("Profil adı en fazla {PROFILE_NAME_MAX} karakter olabilir"),
        });
    }
    if cfg
        .profiles
        .iter()
        .any(|p| p.name == name && except != Some(p.name.as_str()))
    {
        return Err(match locale() {
            Locale::En => format!("A profile named \"{name}\" already exists"),
            Locale::ZhCn => format!("已存在名为“{name}”的配置"),
            Locale::Tr => format!("\"{name}\" adlı bir profil zaten var"),
        });
    }
    Ok(name.to_string())
}

/// Yeni profil: `from` verilirse onun kopyası, yoksa varsayılan değerler (tuş ataması yok,
/// uyku süresi farenin değerinde kalır). Hiç profil yokken oluşturulan ilk profil de yerel
/// kalır (`default_profile` boşaltılır); kullanıcı açıkça varsayılan yapana ya da uygulayana dek
/// donanımın mevcut yuvası/ayarları kendiliğinden ezilmez.
pub fn create_profile(cfg: &mut Config, name: &str, from: Option<&str>) -> Result<(), String> {
    let name = valid_name(cfg, name, None)?;
    let first = cfg.profiles.is_empty();
    let mut p = match from {
        Some(f) => cfg.profile(f).cloned().ok_or_else(|| match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Source profile to copy not found: {f}"),
            crate::i18n::Locale::ZhCn => format!("未找到要复制的源配置：{f}"),
            crate::i18n::Locale::Tr => format!("Kopyalanacak profil bulunamadı: {f}"),
        })?,
        None => Profile {
            keys: Vec::new(),
            sleep_s: None,
            ..Profile::default()
        },
    };
    p.name = name;
    cfg.profiles.push(p);
    if first {
        cfg.default_profile.clear();
    }
    Ok(())
}

/// Profili yeniden adlandırır; oyun bağları, varsayılan ve sabitlenmiş profil adları birlikte
/// güncellenir.
pub fn rename_profile(cfg: &mut Config, old: &str, new: &str) -> Result<(), String> {
    if cfg.profile(old).is_none() {
        return Err(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Profile not found: {old}"),
            crate::i18n::Locale::ZhCn => format!("未找到配置：{old}"),
            crate::i18n::Locale::Tr => format!("Profil bulunamadı: {old}"),
        });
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
        return Err(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Profile not found: {name}"),
            crate::i18n::Locale::ZhCn => format!("未找到配置：{name}"),
            crate::i18n::Locale::Tr => format!("Profil bulunamadı: {name}"),
        });
    }
    if cfg.default_profile == name {
        return Err(crate::i18n::pick(
            "Default profile cannot be deleted; set another profile as default first",
            "无法删除默认配置，请先将其他配置设为默认",
            "Varsayılan profil silinemez; önce başka bir profili varsayılan yapın",
        )
        .into());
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
        return Err(crate::i18n::pick(
            "Program name cannot be empty",
            "程序名称不能为空",
            "Program adı boş olamaz",
        )
        .into());
    }
    if !exe.to_ascii_lowercase().ends_with(".exe") || exe.len() <= 4 {
        return Err(crate::i18n::pick(
            "Program name must end with \".exe\" (e.g. cs2.exe)",
            "程序名称必须以“.exe”结尾（例如 cs2.exe）",
            "Program adı \".exe\" ile bitmeli (ör. cs2.exe)",
        )
        .into());
    }
    if cfg.profile(profile).is_none() {
        return Err(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Profile not found: {profile}"),
            crate::i18n::Locale::ZhCn => format!("未找到配置：{profile}"),
            crate::i18n::Locale::Tr => format!("Profil bulunamadı: {profile}"),
        });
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
    use crate::i18n::{locale, Locale};
    if !(1..=100).contains(&pct) {
        return Err(match locale() {
            Locale::En => format!("Threshold {pct}% must be between 1 and 100"),
            Locale::ZhCn => format!("电量阈值 {pct}% 必须在 1–100 之间"),
            Locale::Tr => format!("Eşik %{pct} 1–100 aralığında olmalı"),
        });
    }
    if cfg.battery.thresholds.contains(&pct) {
        return Err(match locale() {
            Locale::En => format!("Threshold {pct}% already exists"),
            Locale::ZhCn => format!("电量阈值 {pct}% 已存在"),
            Locale::Tr => format!("%{pct} eşiği zaten var"),
        });
    }
    if cfg.battery.thresholds.len() >= MAX_THRESHOLDS {
        return Err(match locale() {
            Locale::En => format!("At most {MAX_THRESHOLDS} battery thresholds are allowed"),
            Locale::ZhCn => format!("最多可设置 {MAX_THRESHOLDS} 个低电量阈值"),
            Locale::Tr => format!("En fazla {MAX_THRESHOLDS} pil eşiği olabilir"),
        });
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

/// Yedek etiketi: `backup-YYYYMMDD-HHMMSS.json` adlı dosyada "14 Ara 2026, 21:07" gibi tarih,
/// diğer adlarda (veya geçersiz ayda) yalnızca dosya adı; yedek yoksa "Henüz yedek alınmadı".
pub fn backup_label(path: Option<&str>) -> String {
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return crate::i18n::pick("No backup yet", "尚未创建备份", "Henüz yedek alınmadı").into();
    };
    let name = file_name(path);
    match backup_stamp(name).and_then(|(year, month, day, hour, minute)| {
        crate::i18n::format_backup_timestamp(
            year as u16,
            month as u8,
            day as u8,
            hour as u8,
            minute as u8,
        )
    }) {
        Some(formatted) => formatted,
        None => name.to_string(),
    }
}

/// `backup-YYYYMMDD-HHMMSS.json` adından (yıl, ay, gün, saat, dakika) çıkarır; ad kalıba
/// uymuyorsa `None`.
fn backup_stamp(name: &str) -> Option<(u32, u32, u32, u32, u32)> {
    let rest = name.strip_prefix("backup-")?.strip_suffix(".json")?;
    let (date, time) = rest.split_once('-')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if date.len() != 8 || time.len() != 6 || !digits(date) || !digits(time) {
        return None;
    }
    Some((
        date[0..4].parse().ok()?,
        date[4..6].parse().ok()?,
        date[6..8].parse().ok()?,
        time[0..2].parse().ok()?,
        time[2..4].parse().ok()?,
    ))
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

/// Yeni ya da kapalı (`0`) bir fiziksel yuva için makul başlangıç DPI değeri.
fn next_stage_dpi(stages: &[u32]) -> u32 {
    let last = stages.iter().rev().copied().find(|&v| v != 0).unwrap_or(400);
    round_dpi(last.saturating_add(NEW_STAGE_STEP))
}

/// Etkin kademe kapalıysa en yakın açık fiziksel yuvaya çeker.
fn rehome_active_stage(stages: &[u32], preferred_from: usize) -> u8 {
    stages
        .iter()
        .enumerate()
        .skip(preferred_from)
        .find(|(_, &v)| v != 0)
        .or_else(|| {
            stages[..preferred_from.min(stages.len())]
                .iter()
                .enumerate()
                .rev()
                .find(|(_, &v)| v != 0)
        })
        .map(|(idx, _)| idx as u8)
        .unwrap_or(0)
}

/// Yeni kademe ekler: seyrek 8 yuvalı tabloda ilk uygun `0` boşluğunu açar; bitişik kısa listede
/// sona ekler (en fazla 8 etkin kademe).
pub fn add_stage(p: &mut Profile) -> Result<(), String> {
    if enabled_stage_count(&p.dpi_stages) >= MAX_STAGES {
        return Err(format!("En fazla {MAX_STAGES} DPI kademesi olabilir"));
    }
    let last_enabled_val = p.dpi_stages.iter().rev().copied().find(|&v| v != 0).unwrap_or(800);
    let next_val = round_dpi(last_enabled_val + NEW_STAGE_STEP);
    if p.dpi_stages.len() < MAX_STAGES {
        p.dpi_stages.push(next_val);
        return Ok(());
    }
    let after_last = p
        .dpi_stages
        .iter()
        .rposition(|&v| v != 0)
        .and_then(|last_idx| {
            p.dpi_stages
                .iter()
                .enumerate()
                .skip(last_idx + 1)
                .find(|(_, &v)| v == 0)
                .map(|(i, _)| i)
        });
    let slot = after_last
        .or_else(|| p.dpi_stages.iter().position(|&v| v == 0))
        .ok_or_else(|| format!("En fazla {MAX_STAGES} DPI kademesi olabilir"))?;
    p.dpi_stages[slot] = next_val;
    Ok(())
}

/// Kapalı (`0`) bir fiziksel yuvayı yeniden etkinleştirir.
pub fn enable_stage(p: &mut Profile, i: usize) {
    let fill = next_stage_dpi(&p.dpi_stages);
    if let Some(slot) = p.dpi_stages.get_mut(i) {
        if *slot == 0 {
            *slot = fill;
        }
    }
}

/// `i`. kademeyi siler ya da seyrek fiziksel yuva tablosunda `0` yaparak kapatır (en az 1 etkin
/// kademe kalır); öteki fiziksel yuvaların sırası kaymaz, etkin kademe açık bir yuvada kalır.
pub fn remove_stage(p: &mut Profile, i: usize) -> Result<(), String> {
    if i >= p.dpi_stages.len() || p.dpi_stages[i] == 0 {
        return Err("Böyle bir kademe yok".into());
    }
    if enabled_stage_count(&p.dpi_stages) <= 1 {
        return Err("En az bir DPI kademesi kalmalı".into());
    }
    if p.dpi_stages.contains(&0) {
        p.dpi_stages[i] = 0;
        let active = usize::from(p.active_stage);
        if active >= p.dpi_stages.len() || p.dpi_stages[active] == 0 {
            p.active_stage = rehome_active_stage(&p.dpi_stages, i);
        }
        return Ok(());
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

/// Sayı kutusuna (`SpinBox`) yazılan ham metni doğrular: yalnızca `[min, max]` aralığındaki
/// geçerli tam sayılar kabul edilir; yarım kalan ya da sınır dışı girişler `None` döner.
pub fn parse_spin_input(text: &str, min: i32, max: i32) -> Option<i32> {
    let v: i32 = text.trim().parse().ok()?;
    (min..=max).contains(&v).then_some(v)
}

/// Odaktaki `SpinBox`ın henüz kesinleşmemiş (Enter/odak kaybı bekleyen) hedefi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpinTarget {
    MouseStage { profile: String, index: usize },
    MouseSleep { profile: String },
    SwitchDelay,
    OsdDuration,
    ScreenWidgetSize,
}

/// Odaktaki `SpinBox`ta yazılı geçerli taslak: sayfa geçişi ya da pencere kapanışında uygulanır.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSpin {
    pub target: SpinTarget,
    pub value: i32,
}

impl PendingSpin {
    /// Taslağı `EditState`'e işler; config gerçekten değiştiyse `true`.
    pub fn apply(&self, st: &mut EditState) -> bool {
        match &self.target {
            SpinTarget::MouseStage { profile, index } => {
                let Some(cur) = st.cfg.profile(profile) else {
                    return false;
                };
                let mut next = cur.clone();
                set_stage(&mut next, *index, self.value.max(0) as u32);
                if next == *cur {
                    return false;
                }
                st.edit_profile(profile, |p| *p = next).is_some()
            }
            SpinTarget::MouseSleep { profile } => {
                let Some(cur) = st.cfg.profile(profile) else {
                    return false;
                };
                if cur.sleep_s.is_none() {
                    return false;
                }
                let val = Some(self.value.clamp(0, i32::from(crate::config::SLEEP_MAX_S)) as u16);
                if cur.sleep_s == val {
                    return false;
                }
                st.edit_profile(profile, |p| p.sleep_s = val).is_some()
            }
            SpinTarget::SwitchDelay => {
                let before = st.cfg.switch_delay_ms;
                st.set_switch_delay(self.value.max(0) as u32);
                st.cfg.switch_delay_ms != before
            }
            SpinTarget::OsdDuration => {
                let before = st.cfg.osd.duration_ms;
                st.set_osd_duration(self.value.max(0) as u32);
                st.cfg.osd.duration_ms != before
            }
            SpinTarget::ScreenWidgetSize => {
                let Some((_, w)) = st.widget() else {
                    return false;
                };
                let size = self
                    .value
                    .clamp(WIDGET_SIZE_RANGE.0, WIDGET_SIZE_RANGE.1) as u8;
                if w.size == size {
                    return false;
                }
                st.edit_widget(|w| w.size = size);
                true
            }
        }
    }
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
    fn sparse_stages_preserve_physical_indices_without_shifting() {
        let mut p = prof(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
        // Yuva 1 kapatılınca yuva 2 dizin 2'de kalır, kaymaz.
        remove_stage(&mut p, 1).unwrap();
        assert_eq!(p.dpi_stages, vec![0, 0, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(p.active_stage, 2);
        // Son etkin yuva kapatılamaz.
        assert!(remove_stage(&mut p, 2).is_err());
        // Yeni kademe eklemek ilk uygun boşluğu doldurur; 0 girilmesi asla sessiz kapatmaz.
        add_stage(&mut p).unwrap();
        assert_eq!(p.dpi_stages, vec![0, 0, 1000, 1400, 0, 0, 0, 0]);
        set_stage(&mut p, 2, 0);
        assert_eq!(p.dpi_stages[2], 50);
        enable_stage(&mut p, 0);
        assert!(p.dpi_stages[0] >= 50);
    }

    #[test]
    fn auto_save_skips_screen_and_keeps_later_edits() {
        let mut st = EditState::new(Config::default());
        assert_eq!(st.auto_save_config(), None);
        st.cfg.screen.auto_min_minutes += 1;
        st.dirty = true;
        assert_eq!(st.auto_save_config(), None);
        st.set_switch_delay(900);
        let sent = st.auto_save_config().unwrap();
        assert_eq!(sent.screen, st.saved.screen);
        assert_eq!(st.flush_config(Some(&sent)), None);
        // Cevap beklenirken yeni düzenleme: korunur ve sonra gönderilir.
        st.set_switch_delay(1200);
        assert!(st.flush_config(Some(&sent)).is_some());
        st.apply_auto_saved(&sent, sent.clone());
        assert_eq!(st.cfg.switch_delay_ms, 1200);
        let again = st.auto_save_config().unwrap();
        st.apply_auto_saved(&again, again.clone());
        assert_eq!(st.auto_save_config(), None);
        // Ekran düzenlemesi düğmeyi bekler.
        assert!(st.dirty);
        assert_ne!(st.cfg.screen, st.saved.screen);
    }

    #[test]
    fn flush_sends_value_reverted_while_in_flight() {
        let mut st = EditState::new(Config::default());
        let old = st.cfg.switch_delay_ms;
        st.set_switch_delay(old + 100);
        let sent = st.auto_save_config().unwrap();
        st.set_switch_delay(old);
        assert_eq!(st.auto_save_config(), None);
        assert_eq!(st.flush_config(Some(&sent)).unwrap().switch_delay_ms, old);
    }

    #[test]
    fn failed_save_with_screen_edit_is_not_resent() {
        let mut st = EditState::new(Config::default());
        st.cfg.screen.auto_min_minutes += 1;
        st.set_switch_delay(900);
        let sent = st.cfg.clone();
        assert!(!st.has_unsent(&sent));
        st.set_switch_delay(1200);
        assert!(st.has_unsent(&sent));
        // Yalnızca ekran kaydında bekleyen öteki düzenlemeler henüz gönderilmemiştir.
        assert!(st.has_unsent(&st.screen_save_config()));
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
    fn empty_config_first_profile_creation_and_concurrent_hub_import() {
        let mut st = EditState::new(Config::default());
        assert!(st.cfg.profiles.is_empty());
        st.create_profile("Günlük", None).unwrap();
        assert_eq!(
            st.cfg.default_profile, "",
            "creating first profile on empty config must stay local until explicitly set as default"
        );
        assert_eq!(st.selected, "Günlük");
        st.set_default("Günlük");
        assert_eq!(st.cfg.default_profile, "Günlük");

        crate::i18n::with_locale(crate::i18n::Locale::En, || {
            assert_eq!(
                st.create_profile("", None).unwrap_err(),
                "Profile name cannot be empty"
            );
        });
        crate::i18n::with_locale(crate::i18n::Locale::ZhCn, || {
            assert_eq!(
                st.create_profile("Günlük", None).unwrap_err(),
                "已存在名为“Günlük”的配置"
            );
        });

        let mut empty = EditState::new(Config::default());
        empty.set_battery_notify(false);
        let sent = empty.auto_save_config().unwrap();
        empty.set_osd_duration(2500);
        let mut returned = sent.clone();
        returned.profiles.push(Profile {
            name: "Varsayılan".into(),
            dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
            active_stage: 2,
            ..Profile::default()
        });
        empty.apply_auto_saved(&sent, returned);
        assert_eq!(empty.cfg.profiles.len(), 1);
        assert_eq!(empty.selected, "Varsayılan");
        assert_eq!(empty.cfg.osd.duration_ms, 2500);
        assert!(empty.dirty);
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
            "13 Ara 2026, 23:19"
        );
        assert_eq!(
            backup_label(Some(r"C:\x\backup-20261214-210700.json")),
            "14 Ara 2026, 21:07"
        );
        assert_eq!(
            backup_label(Some("D:/yedekler/backup-20260101-000000.json")),
            "01 Oca 2026, 00:00"
        );
        assert_eq!(
            backup_label(Some("backup-20260105-090500.json")),
            "05 Oca 2026, 09:05"
        );
        // Kalıba uymayan ad ya da geçersiz ay yalnızca dosya adı olarak gösterilir.
        assert_eq!(
            backup_label(Some(r"C:\yedekler\eski-yedek.json")),
            "eski-yedek.json"
        );
        assert_eq!(backup_label(Some("yedek.json")), "yedek.json");
        assert_eq!(
            backup_label(Some(r"C:\yedekler\backup-2026-1213.json")),
            "backup-2026-1213.json"
        );
        assert_eq!(
            backup_label(Some("backup-20261314-210700.json")),
            "backup-20261314-210700.json"
        );
        assert_eq!(
            backup_label(Some("backup-20260014-210700.json")),
            "backup-20260014-210700.json"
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

    fn screen_state() -> EditState {
        let mut st = EditState::new(cfg3());
        for kind in [
            WidgetKind::BatteryPercent,
            WidgetKind::Dpi,
            WidgetKind::Date,
        ] {
            st.add_widget(kind, String::new());
        }
        st.screen_widget = None;
        st
    }

    #[test]
    fn widget_move_stays_reachable_and_resize_clamps() {
        let mut st = screen_state();
        let bounds = [(8, 8, 60, 40), (8, 56, 50, 28), (8, 100, 90, 18)];
        let drag = st.screen_press(10, 60, &bounds).unwrap();
        assert_eq!(st.screen_widget, Some(1));
        assert!(matches!(drag, Drag::Move { x: 8, .. }));
        st.screen_drag(drag, 1000, 1000);
        let w = st.widget().unwrap().1;
        assert_eq!((w.x, w.y), (124, 124));
        st.screen_drag(drag, -1000, -1000);
        let w = st.widget().unwrap().1;
        assert_eq!((w.x, w.y), (4 - 50, 4 - 28));
        // Seçili parçacığın sağ alt köşesi boyutlandırır.
        let drag = st.screen_press(58, 84, &bounds).unwrap();
        assert_eq!(
            drag,
            Drag::Resize {
                size: 20,
                bar: false
            }
        );
        st.screen_drag(drag, 0, 500);
        assert_eq!(st.widget().unwrap().1.size, 96);
        st.screen_drag(drag, 0, -500);
        assert_eq!(st.widget().unwrap().1.size, 8);
    }

    #[test]
    fn press_picks_topmost_widget_then_background() {
        let mut st = screen_state();
        let bounds = [(0, 0, 50, 50), (10, 10, 50, 50), (200, 200, 5, 5)];
        st.screen_press(20, 20, &bounds);
        assert_eq!(st.screen_widget, Some(1));
        // Boş alanda sürükleme yok; seçim kalkar.
        assert_eq!(st.screen_press(100, 100, &bounds), None);
        assert_eq!(st.screen_widget, None);
    }

    #[test]
    fn auto_update_follows_picture_and_slot() {
        let mut st = EditState::new(cfg3());
        st.set_auto(true, 2);
        assert_eq!(st.cfg.screen.auto_design, None, "resim yoksa açılmaz");
        st.add_widget(WidgetKind::Dpi, String::new());
        assert_eq!(st.design().unwrap().name, "Resim");
        st.move_auto(3);
        assert_eq!(st.cfg.screen.auto_design, None);
        st.set_auto(true, 2);
        st.move_auto(4);
        assert_eq!(st.cfg.screen.auto_design.as_deref(), Some("Resim"));
        assert_eq!(st.cfg.screen.auto_layer, 4);
        st.set_auto(false, 4);
        assert_eq!(st.cfg.screen.auto_design, None);
    }

    #[test]
    fn widget_add_delete_and_auto_minutes_clamp() {
        let mut st = screen_state();
        st.add_widget(WidgetKind::Text, "Merhaba".into());
        assert_eq!(st.screen_widget, Some(3));
        st.delete_widget();
        assert_eq!(st.screen_widget, None);
        assert_eq!(st.design().unwrap().widgets.len(), 3);
        st.edit_screen(|c| c.auto_min_minutes = 1);
        assert_eq!(st.cfg.screen.auto_min_minutes, 30);
    }

    #[test]
    fn chip_click_adds_then_selects_never_removes() {
        let mut st = EditState::new(Config::default());
        st.chip_clicked(WidgetKind::Dpi, String::new());
        assert!(st.has_widget(WidgetKind::Dpi));
        st.chip_clicked(WidgetKind::Date, String::new());
        st.chip_clicked(WidgetKind::Dpi, String::new());
        assert!(st.has_widget(WidgetKind::Dpi) && st.has_widget(WidgetKind::Date));
        assert_eq!(st.widget().map(|(_, w)| w.kind), Some(WidgetKind::Dpi));
        assert_eq!(
            st.design()
                .unwrap()
                .widgets
                .iter()
                .filter(|w| w.kind == WidgetKind::Dpi)
                .count(),
            1
        );
        st.remove_widget_kind(WidgetKind::Dpi);
        assert!(!st.has_widget(WidgetKind::Dpi));
        assert!(st.widget().is_none());
        // Başka bir öğe seçiliyken önündeki silinirse seçim korunur.
        st.chip_clicked(WidgetKind::Dpi, String::new());
        assert_eq!(st.widget().map(|(_, w)| w.kind), Some(WidgetKind::Dpi));
        st.remove_widget_kind(WidgetKind::Date);
        assert_eq!(st.widget().map(|(_, w)| w.kind), Some(WidgetKind::Dpi));
    }

    #[test]
    fn nudge_moves_one_pixel_and_stays_visible() {
        let mut st = EditState::new(Config::default());
        st.chip_clicked(WidgetKind::Dpi, String::new());
        st.place_widget(10, 10);
        st.nudge_widget(1, -1, 30, 12);
        assert_eq!(st.widget().map(|(_, w)| (w.x, w.y)), Some((11, 9)));
        st.place_widget(127, 127);
        st.nudge_widget(50, 50, 30, 12);
        let (_, w) = st.widget().unwrap();
        assert!(w.x < 128 && w.y < 128);
    }

    #[test]
    fn screen_save_leaves_other_edits_pending() {
        let mut st = EditState::new(cfg3());
        st.set_autostart(!st.cfg.autostart);
        assert!(!st.screen_unsaved());
        st.picture_design();
        assert!(st.screen_unsaved());
        let sent = st.screen_save_config();
        assert_eq!(sent.autostart, st.saved.autostart);
        let mut returned = sent.clone();
        returned.screen.designs[0].background.image = Some("kopya.png".into());
        st.apply_screen_saved(&sent.screen, returned);
        assert!(!st.screen_unsaved());
        assert!(st.dirty, "açılışta başlatma hâlâ bekliyor");
        assert_eq!(
            st.cfg.screen.designs[0].background.image.as_deref(),
            Some("kopya.png")
        );
    }

    #[test]
    fn parse_spin_input_checks_bounds_and_integers() {
        assert_eq!(parse_spin_input("1600", 50, 42000), Some(1600));
        assert_eq!(parse_spin_input(" 50 ", 50, 42000), Some(50));
        assert_eq!(parse_spin_input("42000", 50, 42000), Some(42000));
        assert_eq!(parse_spin_input("160", 50, 42000), Some(160));
        // Yarım kalan veya sınır dışı girişler geçersiz sayılır.
        assert_eq!(parse_spin_input("", 50, 42000), None);
        assert_eq!(parse_spin_input("1", 50, 42000), None);
        assert_eq!(parse_spin_input("16", 50, 42000), None);
        assert_eq!(parse_spin_input("49", 50, 42000), None);
        assert_eq!(parse_spin_input("42001", 50, 42000), None);
        assert_eq!(parse_spin_input("-10", 50, 42000), None);
        assert_eq!(parse_spin_input("160.5", 50, 42000), None);
        assert_eq!(parse_spin_input("abc", 50, 42000), None);
        // Uyku süresi için 0 geçerlidir.
        assert_eq!(parse_spin_input("0", 0, 3600), Some(0));
    }

    #[test]
    fn pending_spin_applies_to_all_targets_and_skips_stale() {
        let mut st = EditState::new(cfg3());
        // Fare DPI: "1600" tam yazılır, "160" 50'ye yuvarlanarak 150 olur.
        let p_dpi = PendingSpin {
            target: SpinTarget::MouseStage {
                profile: "Varsayılan".into(),
                index: 0,
            },
            value: 1600,
        };
        assert!(p_dpi.apply(&mut st));
        assert_eq!(st.cfg.profile("Varsayılan").unwrap().dpi_stages[0], 1600);
        assert!(st.dirty);
        // Aynı değer ikinci kez dirty yapmaz.
        st.dirty = false;
        assert!(!p_dpi.apply(&mut st));
        assert!(!st.dirty);
        // Yuvarlama: 160 -> 150.
        let p_round = PendingSpin {
            target: SpinTarget::MouseStage {
                profile: "Varsayılan".into(),
                index: 0,
            },
            value: 160,
        };
        assert!(p_round.apply(&mut st));
        assert_eq!(st.cfg.profile("Varsayılan").unwrap().dpi_stages[0], 150);
        // Silinmiş profil sessizce atlanır.
        let p_missing = PendingSpin {
            target: SpinTarget::MouseStage {
                profile: "Yok".into(),
                index: 0,
            },
            value: 800,
        };
        assert!(!p_missing.apply(&mut st));

        // Uyku süresi: kapalıyken uygulanmaz, açıkken uygulanır.
        let p_sleep = PendingSpin {
            target: SpinTarget::MouseSleep {
                profile: "Varsayılan".into(),
            },
            value: 300,
        };
        st.cfg.profiles[0].sleep_s = None;
        assert!(!p_sleep.apply(&mut st));
        st.cfg.profiles[0].sleep_s = Some(60);
        assert!(p_sleep.apply(&mut st));
        assert_eq!(st.cfg.profiles[0].sleep_s, Some(300));

        // Geçiş gecikmesi ve gösterge süresi.
        assert!(PendingSpin {
            target: SpinTarget::SwitchDelay,
            value: 1500,
        }
        .apply(&mut st));
        assert_eq!(st.cfg.switch_delay_ms, 1500);
        assert!(PendingSpin {
            target: SpinTarget::OsdDuration,
            value: 2500,
        }
        .apply(&mut st));
        assert_eq!(st.cfg.osd.duration_ms, 2500);

        // Ekran öğesi boyutu: seçili öğe yokken uygulanmaz, varken uygulanır.
        let p_widget = PendingSpin {
            target: SpinTarget::ScreenWidgetSize,
            value: 32,
        };
        assert!(!p_widget.apply(&mut st));
        st.chip_clicked(WidgetKind::Dpi, String::new());
        assert!(p_widget.apply(&mut st));
        assert_eq!(st.widget().unwrap().1.size, 32);
    }
}
