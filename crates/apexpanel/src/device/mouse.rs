//! Fare ayarlarını okuma ve uygulama. Cihaz G/Ç'si `MouseLink` ile soyutlanır (alıcı rölesi,
//! kablolu fare ya da test sahtesi). Paket biçimleri `apex-proto` kodlayıcılarındadır; burada
//! yalnızca "ne yazılacak" farkı çıkarılır, yazılır ve geri okunarak doğrulanır.
//!
//! Yuva kuralı (gerçek cihazda doğrulandı): SET 83/84 yalnızca ETKİN yuvaya yazar; SET 5 etkin
//! yuvayı değiştirir ve her yuvanın kendi ayarları vardır. SET'lere fare ack vermez (röle
//! `NotReady` döner); bu hata sayılmaz, geri okuma doğrular.

use super::keys::KeyHooks;
use crate::config::{Profile, SLEEP_MAX_S};
use apex_hid::{HidError, Transport};
use apex_proto::cmd::{
    MOUSE_GET_OPTIONPARAM0, MOUSE_GET_OPTIONPARAM1, MOUSE_SET_KEYMATRIX, RELAY_STATUS,
};
use apex_proto::screen::{CLOCK_CMD, DATA_CMD, PREPARE_CMD};
use apex_proto::{
    apply_checksum, decode_dpi, decode_options0, enabled_stage_count, is_valid_dpi_value,
    is_valid_slot_dpi, rate_code, set_options0, set_options1, set_profile, ChecksumAlgo,
    ChecksumPos, DpiStages, MouseOptions, Options0Change, Options1Change, Packet, SafetyError,
    SafetyMode, MAX_DPI_STAGES,
};
use std::time::Duration;

/// SET'ten sonra geri okumadan önce beklenen süre (apexprobe ile aynı).
pub const SETTLE: Duration = Duration::from_millis(200);
/// Kablolu farede exchange gecikmesi (doğrulanmadı).
const WIRED_DELAY: Duration = Duration::from_millis(10);
/// Kablolu bağlantıda yazılacak en yüksek tarama hızı (daha yükseği kırpılır; kablolu 8000 Hz
/// cihazda sınanmadı).
pub const WIRED_MAX_RATE_HZ: u32 = 1000;
/// Profildeki kaldırma mesafesinin cihaz üst sınırı.
const LIFT_MAX: u8 = 10;
pub const MAX_SLOT: u8 = 7;

pub trait MouseLink {
    /// Fareye bir paket gönderir ve cevabını okur (güvenlik süzgeci G/Ç'den önce çalışır).
    fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError>;

    /// Alıcının röle durumu (F7, yalnızca okuma); alıcı olmayan bağlantıda `None`.
    fn relay_status(&self) -> Option<Result<[u8; 64], HidError>> {
        None
    }

    /// Bu bağlantıdan SET gönderilebilir mi? Cihazda doğrulanmamış taşıyıcılar `false` döner.
    fn writable(&self) -> bool {
        true
    }

    /// Tuş matrisi (80) yazılabilir mi? Kabloluda 80 doğrulanmadığından `wired-write` açık olsa
    /// da kapalıdır (`apexprobe wired-check` 80'i sınamıyor).
    fn keys_writable(&self) -> bool {
        self.writable()
    }

    /// Bu bağlantıdan yazılabilecek en yüksek tarama hızı (Hz); sınır yoksa `None`.
    fn max_rate_hz(&self) -> Option<u32> {
        None
    }

    /// Stand ekranı için alıcının taşıyıcısı (bkz. `device::screen`); alıcı olmayan bağlantıda
    /// `None`.
    fn screen_transport(&self) -> Option<&Transport> {
        None
    }
}

/// Kablolu bağlantıda yazma kapalıyken kullanıcıya gösterilen ileti.
pub const WIRED_WRITE_MSG: &str = "Kablolu bağlantıda ayar yazma henüz doğrulanmadı";

pub fn wired_write_msg() -> &'static str {
    crate::i18n::pick(
        "Writing settings over wired connection is pending verification",
        "有线连接下的参数写入尚待核验",
        WIRED_WRITE_MSG,
    )
}

/// Kablolu bağlantıda tuş matrisi yazımı (80) atlandığında gösterilen ileti.
pub const WIRED_KEYS_MSG: &str =
    "Kablolu bağlantıda tuş atamaları yazılmaz (doğrulanmadı); tuşlara dokunulmadı";

pub fn wired_keys_msg() -> &'static str {
    crate::i18n::pick(
        "Button bindings are not written over wired connection (pending verification); buttons were left untouched",
        "有线连接下不下发按键映射（待核验），已保留原按键设置",
        WIRED_KEYS_MSG,
    )
}

/// Alıcı (stand) üzerinden röle ile.
pub struct DongleLink(pub Transport);

impl MouseLink for DongleLink {
    fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
        self.0.exchange_mouse(p, mode)
    }

    fn relay_status(&self) -> Option<Result<[u8; 64], HidError>> {
        Some(self.0.exchange(
            &Packet::new(RELAY_STATUS),
            SafetyMode::ReadOnly,
            Duration::from_millis(10),
        ))
    }

    fn screen_transport(&self) -> Option<&Transport> {
        Some(&self.0)
    }
}

/// Doğrudan (röle olmadan) alınan cevabı röle akışıyla aynı biçime sokar: ilk bayt komut değilse
/// `InvalidResponse` (ham cevabı taşır). 208/209 yankısız cevap verir; çağıranlar bunu ham
/// haliyle kullanır, öteki komutlarda bayat tampon geçersiz sayılır.
pub fn echo_checked(p: &Packet, r: [u8; 64]) -> Result<[u8; 64], HidError> {
    if r[0] == p.cmd() {
        Ok(r)
    } else {
        Err(HidError::InvalidResponse {
            expected: p.cmd(),
            got: r[0],
            raw: Box::new(r),
        })
    }
}

/// Kablolu fare (röle yok). Okuma serbest; YAZMA yalnızca `write` bayrağı açıkken (config'te
/// `wired-write`, varsayılan kapalı: taşıyıcı `apexprobe wired-check --yaz` ile doğrulanana dek).
pub struct WiredLink {
    transport: Transport,
    write: bool,
}

impl WiredLink {
    pub fn new(transport: Transport, write: bool) -> Self {
        Self { transport, write }
    }
}

impl MouseLink for WiredLink {
    fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
        // Savunma katmanı: üst katmanlar `writable()`/`keys_writable()` ile zaten durdurur. Tuş
        // matrisi (80) kabloluda bayrak açık olsa da gönderilmez.
        // Ekran/saat komutları kablolu farede yoktur (ekran standdadır).
        if matches!(p.cmd(), PREPARE_CMD | DATA_CMD | CLOCK_CMD) {
            return Err(HidError::Blocked(SafetyError::NotAllowedWrite(p.cmd())));
        }
        if mode == SafetyMode::Write && (!self.write || p.cmd() == MOUSE_SET_KEYMATRIX) {
            return Err(HidError::Blocked(SafetyError::NotAllowedWrite(p.cmd())));
        }
        echo_checked(p, self.transport.exchange(p, mode, WIRED_DELAY)?)
    }

    fn writable(&self) -> bool {
        self.write
    }

    fn keys_writable(&self) -> bool {
        false
    }

    fn max_rate_hz(&self) -> Option<u32> {
        Some(WIRED_MAX_RATE_HZ)
    }
}

/// Her SET'ten hemen önce orijinal sürücüyü taze denetleyen sarmalayıcı: çalışıyorsa
/// `OriginalDriverRunning` döner ve aygıta hiçbir şey gönderilmez. Denetim enjekte edilir
/// (üretimde `guard::original_driver_running`).
pub struct GuardedLink {
    inner: Box<dyn MouseLink>,
    driver_running: Box<dyn Fn() -> bool>,
}

impl GuardedLink {
    pub fn new(inner: Box<dyn MouseLink>, driver_running: Box<dyn Fn() -> bool>) -> Self {
        Self {
            inner,
            driver_running,
        }
    }
}

impl MouseLink for GuardedLink {
    fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
        if mode == SafetyMode::Write && (self.driver_running)() {
            return Err(HidError::OriginalDriverRunning);
        }
        self.inner.query(p, mode)
    }

    fn relay_status(&self) -> Option<Result<[u8; 64], HidError>> {
        self.inner.relay_status()
    }

    fn writable(&self) -> bool {
        self.inner.writable()
    }

    fn keys_writable(&self) -> bool {
        self.inner.keys_writable()
    }

    fn max_rate_hz(&self) -> Option<u32> {
        self.inner.max_rate_hz()
    }

    fn screen_transport(&self) -> Option<&Transport> {
        self.inner.screen_transport()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MouseError {
    /// Röle hazır olmadı: fare uykuda ya da menzil dışında.
    Asleep,
    /// Orijinal AJAZZ sürücüsü çalışıyor: yazma yapılmadı, tutamaçlar bırakılmalı.
    Driver,
    /// Aygıt G/Ç'si bozuldu (zaman aşımı, HID hatası, aygıt yok): taşıyıcı yeniden açılmalı.
    Dead(String),
    /// İstek ya da cevap geçersiz; aygıt sağlam.
    Failed(String),
}

impl std::fmt::Display for MouseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MouseError::Asleep => f.write_str(crate::i18n::pick(
                "Mouse is asleep or out of range",
                "鼠标处于休眠状态或超出信号范围",
                "Fare uykuda ya da menzil dışında",
            )),
            MouseError::Driver => f.write_str(crate::i18n::pick(
                "Official AJAZZ driver is open",
                "黑爵官方驱动已打开",
                "Orijinal AJAZZ sürücüsü açık",
            )),
            MouseError::Dead(m) | MouseError::Failed(m) => f.write_str(m),
        }
    }
}

impl From<HidError> for MouseError {
    fn from(e: HidError) -> Self {
        match e {
            HidError::NotReady => MouseError::Asleep,
            HidError::OriginalDriverRunning => MouseError::Driver,
            HidError::Timeout | HidError::Hid(_) | HidError::NotFound => {
                MouseError::Dead(e.to_string())
            }
            HidError::Blocked(_) | HidError::InvalidResponse { .. } => {
                MouseError::Failed(e.to_string())
            }
        }
    }
}

fn failed<E: std::fmt::Display>(e: E) -> MouseError {
    MouseError::Failed(e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Hiçbir SET gönderilmedi (ayarlar zaten istenen gibiydi).
    Unchanged,
    Written {
        packets: u8,
    },
}

/// Uygulanacak ayarlar; `None` alan değiştirilmez ve doğrulanmaz.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    pub rate_hz: Option<u32>,
    pub debounce_ms: Option<u8>,
    pub lift_cutoff: Option<u8>,
    pub angle_snap: Option<bool>,
    pub x_sensitivity: Option<u8>,
    pub y_sensitivity: Option<u8>,
    /// 2.4G uyku süresi (saniye); 83 `[44..46]` u16 LE. Öteki uyku alanları aynen korunur.
    pub sleep_s: Option<u16>,
    pub stages: Option<Vec<u32>>,
    pub stages_y: Option<Vec<u32>>,
    pub colors: Option<Vec<[u8; 3]>>,
    pub active_stage: Option<u8>,
}

impl Want {
    /// Config profilinden. Kaldırma mesafesi config'te kırpılmadığından 0..=10'a kırpılır.
    pub fn from_profile(p: &Profile) -> Want {
        Want {
            rate_hz: Some(p.report_rate_hz),
            debounce_ms: Some(p.debounce_ms),
            lift_cutoff: Some(p.lift_cutoff.min(LIFT_MAX)),
            angle_snap: Some(p.angle_snap),
            x_sensitivity: None,
            y_sensitivity: None,
            sleep_s: p.sleep_s,
            stages: Some(p.dpi_stages.clone()),
            stages_y: None,
            colors: None,
            active_stage: Some(p.active_stage),
        }
    }

    fn has_options0(&self) -> bool {
        self.rate_hz.is_some()
            || self.debounce_ms.is_some()
            || self.lift_cutoff.is_some()
            || self.angle_snap.is_some()
            || self.x_sensitivity.is_some()
            || self.y_sensitivity.is_some()
            || self.sleep_s.is_some()
    }

    /// Aygıta hiçbir şey gönderilmeden önce değerlerin kodlayıcıya güvenli olduğunu doğrular;
    /// böylece yazmanın ortasında kodlama hatası (yarım yazma) olmaz.
    pub fn validate(&self) -> Result<(), MouseError> {
        use crate::i18n::pick;
        if self.rate_hz.is_some_and(|hz| rate_code(hz).is_none()) {
            return Err(failed(pick(
                "polling rate is unsupported",
                "不支持该回报率",
                "tarama hızı desteklenmiyor",
            )));
        }
        if self.debounce_ms.is_some_and(|v| v > 50) {
            return Err(failed(pick(
                "debounce must be 0..=50",
                "消抖时间必须在 0..=50 之间",
                "debounce 0..=50 olmalı",
            )));
        }
        if self.lift_cutoff.is_some_and(|v| v > LIFT_MAX) {
            return Err(failed(pick(
                "lift-off distance must be 0..=10",
                "静默高度必须在 0..=10 之间",
                "kaldırma mesafesi 0..=10 olmalı",
            )));
        }
        if [self.x_sensitivity, self.y_sensitivity]
            .into_iter()
            .flatten()
            .any(|v| !(1..=200).contains(&v))
        {
            return Err(failed(pick(
                "X/Y sensitivity must be 1..=200",
                "X/Y 灵敏度必须在 1..=200 之间",
                "x/y hassasiyeti 1..=200 olmalı",
            )));
        }
        if self.sleep_s.is_some_and(|v| v > SLEEP_MAX_S) {
            return Err(failed(pick(
                "sleep timeout must be 0..=3600 s",
                "休眠时间必须在 0..=3600 秒之间",
                "uyku süresi 0..=3600 sn olmalı",
            )));
        }
        if let Some(s) = &self.stages {
            if s.is_empty() || s.len() > MAX_DPI_STAGES || enabled_stage_count(s) == 0 {
                return Err(failed(pick(
                    "DPI stage count must be 1..=8",
                    "DPI 档位数量必须在 1..=8 之间",
                    "DPI kademe sayısı 1..=8 olmalı",
                )));
            }
            if s.iter().any(|&v| !is_valid_slot_dpi(v)) {
                return Err(failed(pick(
                    "DPI value must be 0 (disabled) or a multiple of 50 within 50..=42000",
                    "DPI 值必须为 0（已关闭）或 50..=42000 范围内 50 的倍数",
                    "DPI değeri 0 (kapalı) ya da 50..=42000 aralığında ve 50'nin katı olmalı",
                )));
            }
            if self
                .active_stage
                .is_some_and(|a| usize::from(a) >= s.len() || s[usize::from(a)] == 0)
            {
                return Err(failed(pick(
                    "active stage must point to an enabled DPI slot",
                    "当前档位必须指向已启用的 DPI 槽位",
                    "etkin kademe açık bir DPI yuvasını göstermeli",
                )));
            }
        }
        if let Some(ys) = &self.stages_y {
            let Some(xs) = &self.stages else {
                return Err(failed(pick(
                    "Y DPI list requires X DPI stages",
                    "Y 轴 DPI 列表需同时提供 X 轴档位",
                    "y DPI listesi x kademeleriyle birlikte verilmeli",
                )));
            };
            if ys.len() != xs.len() {
                return Err(failed(pick(
                    "Y DPI stage count must match X",
                    "Y 轴 DPI 档位数量必须与 X 轴一致",
                    "y DPI kademe sayısı x ile aynı olmalı",
                )));
            }
            for (&x, &y) in xs.iter().zip(ys.iter()) {
                if (x == 0) != (y == 0) || (y != 0 && !is_valid_dpi_value(y)) {
                    return Err(failed(pick(
                        "Y DPI slot must match X enabled/disabled state and be a multiple of 50",
                        "Y 轴 DPI 槽位开关状态必须与 X 轴一致且为 50 的倍数",
                        "Y DPI değeri X ile aynı açık/kapalı durumda ve 50'nin katı olmalı",
                    )));
                }
            }
        }
        if let Some(cols) = &self.colors {
            if cols.len() > MAX_DPI_STAGES {
                return Err(failed(pick(
                    "at most 8 DPI stage colors are allowed",
                    "最多支持 8 个 DPI 档位颜色",
                    "DPI renk sayısı en fazla 8 olmalı",
                )));
            }
            if let Some(xs) = &self.stages {
                if cols.len() != xs.len() {
                    return Err(failed(pick(
                        "DPI color count must match stage count",
                        "DPI 颜色数量必须与档位数量一致",
                        "DPI renk sayısı kademe sayısıyla aynı olmalı",
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Sağlamalı (BIT7, ters toplam) GET isteği; 212 için `[1]` yuvadır.
pub fn get_request(cmd: u8, slot: Option<u8>) -> Packet {
    let mut p = Packet::new(cmd);
    if let Some(s) = slot {
        p.0[1] = s;
    }
    apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    p
}

/// Okuma gönderir. Komut yankısız cevaplar (`InvalidResponse`) ham haliyle döner; geçerlilik
/// çağıranın çözücüsüne aittir.
pub fn get_raw(l: &dyn MouseLink, cmd: u8, slot: Option<u8>) -> Result<[u8; 64], MouseError> {
    match l.query(&get_request(cmd, slot), SafetyMode::ReadOnly) {
        Ok(r) => Ok(r),
        Err(HidError::InvalidResponse { raw, .. }) => Ok(*raw),
        Err(e) => Err(e.into()),
    }
}

/// Okuma gönderir; komut yankısı olmayan cevap (`InvalidResponse`) hatadır.
pub fn get_checked(l: &dyn MouseLink, cmd: u8) -> Result<[u8; 64], MouseError> {
    l.query(&get_request(cmd, None), SafetyMode::ReadOnly)
        .map_err(Into::into)
}

pub fn read_211(l: &dyn MouseLink) -> Result<([u8; 64], MouseOptions), MouseError> {
    let r = get_raw(l, MOUSE_GET_OPTIONPARAM0, None)?;
    let o = decode_options0(&r).map_err(|e| {
        failed(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("invalid 211 reply: {e}"),
            crate::i18n::Locale::ZhCn => format!("211 响应无效：{e}"),
            crate::i18n::Locale::Tr => format!("211 cevabı geçersiz: {e}"),
        })
    })?;
    Ok((r, o))
}

pub fn read_212(l: &dyn MouseLink, slot: u8) -> Result<([u8; 64], DpiStages), MouseError> {
    let r = get_raw(l, MOUSE_GET_OPTIONPARAM1, Some(slot))?;
    let d = decode_dpi(&r).map_err(|e| {
        failed(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("invalid 212 reply: {e}"),
            crate::i18n::Locale::ZhCn => format!("212 响应无效：{e}"),
            crate::i18n::Locale::Tr => format!("212 cevabı geçersiz: {e}"),
        })
    })?;
    // Kaymış ya da yer değiştirmiş cevap yanlış yuva verisi sayılır.
    if r[1] != slot {
        let got = r[1];
        return Err(failed(match crate::i18n::locale() {
            crate::i18n::Locale::En => {
                format!("212 reply came from wrong slot: expected {slot}, got {got}")
            }
            crate::i18n::Locale::ZhCn => {
                format!("212 响应槽位不匹配：期望 {slot}，实际返回 {got}")
            }
            crate::i18n::Locale::Tr => {
                format!("212 cevabı yanlış yuvadan: istenen {slot}, gelen {got}")
            }
        }));
    }
    Ok((r, d))
}

/// Etkin yuvanın ayarlarını okur: (profil, ham 211, ham 212). Profil adı "Varsayılan"dır;
/// çağıran adlandırır.
pub fn read_profile(l: &dyn MouseLink) -> Result<(Profile, [u8; 64], [u8; 64]), MouseError> {
    let (r211, o) = read_211(l)?;
    let (r212, d) = read_212(l, o.profile)?;
    let p = Profile {
        name: "Varsayılan".into(),
        dpi_stages: d.stages,
        active_stage: d.active,
        report_rate_hz: o.report_rate_hz,
        debounce_ms: o.debounce_ms,
        lift_cutoff: o.lift_cutoff,
        angle_snap: o.angle_snap,
        sleep_s: Some(o.sleep.rf_s),
        keys: Vec::new(),
    };
    Ok((p, r211, r212))
}

/// SET'i `SafetyMode::Write` ile gönderir; ack gelmemesi (`NotReady`) hata sayılmaz.
pub(super) fn send_set(l: &dyn MouseLink, p: &Packet) -> Result<(), MouseError> {
    match l.query(p, SafetyMode::Write) {
        Ok(_) | Err(HidError::NotReady) | Err(HidError::InvalidResponse { .. }) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn diff0(o: &MouseOptions, w: &Want) -> Options0Change {
    Options0Change {
        report_rate_hz: w.rate_hz.filter(|&v| v != o.report_rate_hz),
        debounce_ms: w.debounce_ms.filter(|&v| v != o.debounce_ms),
        lift_cutoff: w.lift_cutoff.filter(|&v| v != o.lift_cutoff),
        angle_snap: w.angle_snap.filter(|&v| v != o.angle_snap),
        x_sensitivity: w.x_sensitivity.filter(|&v| v != o.x_sensitivity),
        y_sensitivity: w.y_sensitivity.filter(|&v| v != o.y_sensitivity),
    }
}

/// 83'ün `[44..46]` alanı (2.4G uyku, u16 LE); `apex-proto` kodlayıcısı bu alanı cevaptan
/// kopyalar, istenen değer paket kurulduktan sonra yazılıp sağlama yeniden hesaplanır.
fn diff_sleep(o: &MouseOptions, w: &Want) -> Option<u16> {
    w.sleep_s.filter(|&v| v != o.sleep.rf_s)
}

fn build_set0(
    raw211: &[u8; 64],
    ch: &Options0Change,
    sleep_s: Option<u16>,
) -> Result<Packet, MouseError> {
    let mut p = set_options0(raw211, ch).map_err(failed)?;
    if let Some(v) = sleep_s {
        p.0[44..46].copy_from_slice(&v.to_le_bytes());
        apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    }
    Ok(p)
}

fn diff1(d: &DpiStages, w: &Want) -> Options1Change {
    let cur_colors = &d.colors[..d.stages.len()];
    Options1Change {
        active_stage: w.active_stage.filter(|&v| v != d.active),
        stages: w.stages.clone().filter(|v| *v != d.stages),
        stages_y: w.stages_y.clone().filter(|v| *v != d.stages_y),
        colors: w.colors.clone().filter(|v| v.as_slice() != cur_colors),
    }
}

/// Profili `slot` yuvasına uygular (bkz. modül notu): etkin yuva `slot` değilse önce yuvayı
/// değiştirir, sonra yalnızca farklı alanları yazar, geri okuyup doğrular.
/// Yuva değişiminden sonra, o yuvada ilk SET 83'ten ÖNCE çağrılır: (yuva, o yuvanın ham 211'i).
/// `Err` yazmayı durdurur (yedeğe ek kayıt yazılamadıysa yuvanın ayarlarına dokunulmaz).
pub type SlotObserver<'a> = &'a mut dyn FnMut(u8, &[u8; 64]) -> Result<(), MouseError>;

pub fn apply_observed(
    l: &dyn MouseLink,
    want: &Profile,
    slot: u8,
    obs: SlotObserver,
    hooks: &mut KeyHooks,
) -> Result<ApplyOutcome, MouseError> {
    apply_profile(l, want, slot, SETTLE, obs, hooks)
}

/// Profilin fare ayarlarını (`apply_want`), ardından tuş atamalarını (`keys::apply_keys`) uygular.
/// Profilin `keys` alanı boşsa ve yedekte bu yuvanın özgün matrisi varsa ilk 6 giriş o özgün
/// matrise döndürülür (öteki profillerin bıraktığı atamalar yuvada kalmasın); yedekte yoksa
/// tuşlara dokunulmaz. Tuş listesi geçersizse aygıta hiç dokunulmadan reddedilir.
fn apply_profile(
    l: &dyn MouseLink,
    want: &Profile,
    slot: u8,
    settle: Duration,
    obs: SlotObserver,
    hooks: &mut KeyHooks,
) -> Result<ApplyOutcome, MouseError> {
    let own = super::keys::profile_codes(want)?;
    // `keys` boşken yedekteki özgün matrise dönüş: bir hata profili başarısız saymaz (uyarı).
    let restoring = own.is_none() && hooks.original.is_some();
    let codes = own.or(hooks.original);
    let w = Want::from_profile(want);
    let out = apply_want(l, slot, &w, settle, obs)?;
    let Some(codes) = codes else { return Ok(out) };
    if !l.keys_writable() {
        // Kablolu: ayarlar yazıldı, tuşlar atlanır (profil başarısız sayılmaz).
        let msg = wired_keys_msg();
        hooks.warnings.push(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Slot {slot}: {msg}"),
            crate::i18n::Locale::ZhCn => format!("槽位 {slot}：{msg}"),
            crate::i18n::Locale::Tr => format!("Yuva {slot}: {msg}"),
        });
        return Ok(out);
    }
    let k = match super::keys::apply_keys(
        l,
        slot,
        &codes,
        settle,
        &mut *hooks.record,
        if restoring {
            super::keys::KeyMode::Original
        } else {
            super::keys::KeyMode::Apply
        },
    ) {
        Ok(k) => k,
        Err(MouseError::Failed(m)) if restoring => {
            hooks.warnings.push(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!(
                    "Slot {slot}: could not restore original button matrix; buttons left untouched ({m})"
                ),
                crate::i18n::Locale::ZhCn => {
                    format!("槽位 {slot}：无法恢复原始按键矩阵，已保留原按键不变（{m}）")
                }
                crate::i18n::Locale::Tr => format!(
                    "Yuva {slot}: özgün tuş matrisine dönülemedi, tuşlara dokunulmadı ({m})"
                ),
            });
            return Ok(out);
        }
        Err(e) => return Err(e),
    };
    Ok(match (out, k) {
        (ApplyOutcome::Unchanged, ApplyOutcome::Unchanged) => ApplyOutcome::Unchanged,
        (a, b) => ApplyOutcome::Written {
            packets: packets_of(a) + packets_of(b),
        },
    })
}

fn packets_of(o: ApplyOutcome) -> u8 {
    match o {
        ApplyOutcome::Unchanged => 0,
        ApplyOutcome::Written { packets } => packets,
    }
}

pub fn apply_want(
    l: &dyn MouseLink,
    slot: u8,
    want: &Want,
    settle: Duration,
    obs: SlotObserver,
) -> Result<ApplyOutcome, MouseError> {
    if !l.writable() {
        return Err(failed(wired_write_msg()));
    }
    if slot > MAX_SLOT {
        return Err(failed(crate::i18n::pick(
            "slot must be 0..=7",
            "槽位必须在 0..=7 之间",
            "yuva 0..=7 olmalı",
        )));
    }
    want.validate()?;
    // Bağlantının desteklemediği yüksek tarama hızı (kablolu) en yüksek değere kırpılır; profil
    // uygulaması da yedekten geri yükleme de bu yoldan geçer.
    let clamped;
    let want = match (l.max_rate_hz(), want.rate_hz) {
        (Some(max), Some(hz)) if hz > max => {
            clamped = Want {
                rate_hz: Some(max),
                ..want.clone()
            };
            &clamped
        }
        _ => want,
    };
    let mut packets = 0u8;
    let (mut raw211, mut o0) = read_211(l)?;
    if o0.profile != slot {
        // Yalnızca DPI alanları isteniyorsa 212 başka yuvadan da okunabilir: fark yoksa yuva
        // değiştirilmez (yedekten geri yüklemede gereksiz iki geçişi önler).
        if !want.has_options0() {
            let (_, d) = read_212(l, slot)?;
            if diff1(&d, want) == Options1Change::default() {
                return Ok(ApplyOutcome::Unchanged);
            }
        }
        send_set(l, &set_profile(slot).map_err(failed)?)?;
        packets += 1;
        std::thread::sleep(settle);
        let (r, o) = read_211(l)?;
        if o.profile != slot {
            return Err(failed("doğrulanamadı: profil yuvası değişmedi"));
        }
        // Yuvanın dokunulmamış 211'i: yedeğe ek kayıt olarak yazılabilsin.
        obs(slot, &r)?;
        raw211 = r;
        o0 = o;
    }
    let (raw212, d) = read_212(l, slot)?;
    let ch0 = diff0(&o0, want);
    let sl0 = diff_sleep(&o0, want);
    let ch1 = diff1(&d, want);
    let (empty0, empty1) = (
        ch0 == Options0Change::default() && sl0.is_none(),
        ch1 == Options1Change::default(),
    );
    if empty0 && empty1 {
        return Ok(if packets == 0 {
            ApplyOutcome::Unchanged
        } else {
            ApplyOutcome::Written { packets }
        });
    }
    // İki paket de gönderimden ÖNCE kurulur: kodlama hatası yarım yazma bırakmaz.
    let p0 = if empty0 {
        None
    } else {
        Some(build_set0(&raw211, &ch0, sl0)?)
    };
    let p1 = if empty1 {
        None
    } else {
        Some(set_options1(&raw212, &ch1).map_err(failed)?)
    };
    for p in [p0, p1].into_iter().flatten() {
        send_set(l, &p)?;
        packets += 1;
        std::thread::sleep(settle);
    }
    // Geri okuma: yeniden deneme yok; uyuşmazlık hatadır.
    let (_, o) = read_211(l)?;
    let (_, d) = read_212(l, slot)?;
    if o.profile != slot {
        return Err(failed("doğrulanamadı: etkin yuva beklenenden farklı"));
    }
    let (rest0, rest1) = (diff0(&o, want), diff1(&d, want));
    let rest_sleep = diff_sleep(&o, want);
    if rest0 != Options0Change::default()
        || rest_sleep.is_some()
        || rest1 != Options1Change::default()
    {
        return Err(failed(format!(
            "doğrulanamadı: geri okunan değerler istenenle uyuşmuyor ({rest0:?} {rest_sleep:?} {rest1:?})"
        )));
    }
    Ok(ApplyOutcome::Written { packets })
}

/// Testlerde ortak sahte fare: yuva başına 211/212 durumu tutar, gerçek taşıyıcı gibi güvenlik
/// süzgecini G/Ç'den önce uygular ve SET'lere `NotReady` döner.
#[cfg(test)]
pub mod fake {
    use super::*;
    use apex_proto::{check, SafetyMode};
    use std::cell::RefCell;

    pub struct State {
        pub active: u8,
        pub o0: [[u8; 64]; 8],
        pub o1: [[u8; 64]; 8],
        pub log: Vec<(u8, SafetyMode)>,
        pub asleep: bool,
        pub ignore_writes: bool,
        /// 128/143 yankısız (geçersiz) cevap versin.
        pub bad_info: bool,
        /// Yuva başına tuş matrisi (208/80).
        pub keys: [[[u8; 4]; 16]; 8],
        /// Gelen 80 paketleri: (yuva, indeks, kod).
        pub key_writes: Vec<(u8, u8, [u8; 4])>,
        /// Her tuş yazımı ayrıca 7. girişi de bozsun (kenar etki).
        pub key_collateral: bool,
        /// Bu indeksteki tuş yazımları sessizce düşer (RF kaybı).
        pub key_drop: Option<u8>,
        /// `key_collateral` yalnızca bu kadar yazımdan SONRAKİ yazımlarda devreye girer.
        pub key_collateral_after: usize,
        /// `key_drop` yalnızca bu kadar yazımdan SONRAKİ yazımlarda devreye girer.
        pub key_drop_after: usize,
    }

    /// Fabrika matrisi (docs/protocol.md): sol, sağ, orta, ileri, geri, DPI döngüsü, 6 boş,
    /// 4 tekerlek girişi.
    pub fn default_matrix() -> [[u8; 4]; 16] {
        let mut m = [[0u8; 4]; 16];
        let d: [[u8; 4]; 6] = [
            [1, 0, 0xF0, 0],
            [1, 0, 0xF1, 0],
            [1, 0, 0xF2, 0],
            [1, 0, 0xF4, 0],
            [1, 0, 0xF3, 0],
            [0x14, 0, 0, 0],
        ];
        m[..6].copy_from_slice(&d);
        m[12] = [1, 0, 0xF9, 1];
        m[13] = [1, 0, 0xF9, 0xFF];
        m[14] = [1, 0, 0xF5, 1];
        m[15] = [1, 0, 0xF5, 0xFF];
        m
    }

    pub struct FakeMouse(pub RefCell<State>);

    pub fn reply_211(hz: u32, debounce: u8, lift: u8, angle: bool) -> [u8; 64] {
        let mut r = [0u8; 64];
        r[0] = 0xD3;
        r[9] = rate_code(hz).unwrap();
        r[10] = debounce;
        r[24] = 0x01;
        r[40..46].copy_from_slice(&[0x14, 0x00, 0x00, 0x00, 0x2C, 0x01]);
        r[50] = 100;
        r[51] = 100;
        r[52] = lift;
        r[53] = u8::from(angle);
        r
    }

    pub fn reply_212(stages: &[u32], active: u8) -> [u8; 64] {
        let mut r = [0u8; 64];
        r[0] = 0xD4;
        r[2] = active;
        r[3] = stages.len().clamp(1, 8) as u8;
        for (i, &v) in stages.iter().enumerate() {
            let b = (v as u16).to_le_bytes();
            r[8 + 2 * i..10 + 2 * i].copy_from_slice(&b);
            r[24 + 2 * i..26 + 2 * i].copy_from_slice(&b);
        }
        r[40] = 0xFF;
        r
    }

    impl FakeMouse {
        /// Yuva 0 etkin: 1000 Hz, debounce 4, kaldırma 1, 800/1600/3200 DPI (etkin 0).
        /// Yuva 1: 500 Hz, 1200/2400 DPI.
        pub fn new() -> FakeMouse {
            let mut o0 = [reply_211(1000, 4, 1, false); 8];
            let mut o1 = [reply_212(&[800, 1600, 3200], 0); 8];
            o0[1] = reply_211(500, 4, 1, false);
            o1[1] = reply_212(&[1200, 2400], 0);
            FakeMouse(RefCell::new(State {
                active: 0,
                o0,
                o1,
                log: Vec::new(),
                asleep: false,
                ignore_writes: false,
                bad_info: false,
                keys: [default_matrix(); 8],
                key_writes: Vec::new(),
                key_collateral: false,
                key_drop: None,
                key_collateral_after: 0,
                key_drop_after: 0,
            }))
        }

        /// Gönderilen SET komutları (bit 7 sıfır olanlar), sırayla.
        pub fn sets(&self) -> Vec<u8> {
            self.0
                .borrow()
                .log
                .iter()
                .map(|(c, _)| *c)
                .filter(|c| c & 0x80 == 0)
                .collect()
        }

        pub fn calls(&self) -> usize {
            self.0.borrow().log.len()
        }

        pub fn set_asleep(&self, v: bool) {
            self.0.borrow_mut().asleep = v;
        }
    }

    /// Kablolu fareyi taklit eder: okuma serbest, `writable() == false`.
    pub struct ReadOnlyFake(pub FakeMouse);

    impl MouseLink for ReadOnlyFake {
        fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
            self.0.query(p, mode)
        }

        fn writable(&self) -> bool {
            false
        }
    }

    /// Kablolu fareyi bayrakla taklit eder (`WiredLink` gibi): `write` kapalıyken `writable()`
    /// false; her durumda tarama hızı üst sınırı `WIRED_MAX_RATE_HZ`.
    pub struct WiredFake {
        pub mouse: std::rc::Rc<FakeMouse>,
        pub write: bool,
    }

    impl MouseLink for WiredFake {
        fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
            if mode == SafetyMode::Write && !self.write {
                return Err(HidError::Blocked(SafetyError::NotAllowedWrite(p.cmd())));
            }
            self.mouse.query(p, mode)
        }

        fn writable(&self) -> bool {
            self.write
        }

        fn keys_writable(&self) -> bool {
            false
        }

        fn max_rate_hz(&self) -> Option<u32> {
            Some(WIRED_MAX_RATE_HZ)
        }
    }

    impl MouseLink for std::rc::Rc<WiredFake> {
        fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
            (**self).query(p, mode)
        }

        fn writable(&self) -> bool {
            (**self).writable()
        }

        fn keys_writable(&self) -> bool {
            (**self).keys_writable()
        }

        fn max_rate_hz(&self) -> Option<u32> {
            (**self).max_rate_hz()
        }
    }

    impl MouseLink for std::rc::Rc<FakeMouse> {
        fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
            (**self).query(p, mode)
        }
    }

    impl MouseLink for FakeMouse {
        fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
            check(p.cmd(), mode)?;
            let mut s = self.0.borrow_mut();
            s.log.push((p.cmd(), mode));
            if s.asleep {
                return Err(HidError::NotReady);
            }
            if p.cmd() & 0x80 == 0 {
                // SET: sağlama doğru olmalı.
                let sum = p.0[..7].iter().fold(0u8, |a, &b| a.wrapping_add(b));
                assert_eq!(p.0[7], 0xFF - sum, "SET {} sağlaması", p.cmd());
            }
            let a = usize::from(s.active);
            match p.cmd() {
                211 => {
                    let mut r = s.o0[a];
                    r[8] = s.active;
                    Ok(r)
                }
                212 => {
                    let slot = usize::from(p.0[1]);
                    let mut r = s.o1[slot];
                    r[1] = p.0[1];
                    Ok(r)
                }
                // Gerçek cihaz gibi: 208 komut yankısı olmadan yuvanın matrisini döndürür.
                208 => {
                    let mut r = [0u8; 64];
                    for (i, e) in s.keys[usize::from(p.0[1]) % 8].iter().enumerate() {
                        r[4 * i..4 * i + 4].copy_from_slice(e);
                    }
                    Err(HidError::InvalidResponse {
                        expected: 208,
                        got: r[0],
                        raw: Box::new(r),
                    })
                }
                80 => {
                    let (slot, idx) = (p.0[1], usize::from(p.0[2]));
                    let mut code = [0u8; 4];
                    code.copy_from_slice(&p.0[8..12]);
                    s.key_writes.push((slot, p.0[2], code));
                    let dropped =
                        s.key_drop == Some(p.0[2]) && s.key_writes.len() > s.key_drop_after;
                    if !s.ignore_writes && !dropped {
                        s.keys[usize::from(slot) % 8][idx] = code;
                        if s.key_collateral && s.key_writes.len() > s.key_collateral_after {
                            s.keys[usize::from(slot) % 8][7] = [9, 9, 9, 9];
                        }
                    }
                    Err(HidError::NotReady)
                }
                209 => Err(HidError::InvalidResponse {
                    expected: p.cmd(),
                    got: 0x01,
                    raw: Box::new({
                        let mut r = [0u8; 64];
                        r[0] = 0x01;
                        r[2] = 0xF0;
                        r
                    }),
                }),
                128 | 143 if s.bad_info => Err(HidError::InvalidResponse {
                    expected: p.cmd(),
                    got: 0,
                    raw: Box::new([0u8; 64]),
                }),
                128 | 143 => {
                    let mut r = [0u8; 64];
                    r[0] = p.cmd();
                    r[1] = 0x07;
                    Ok(r)
                }
                5 => {
                    if !s.ignore_writes {
                        s.active = p.0[1];
                    }
                    Err(HidError::NotReady)
                }
                83 => {
                    if !s.ignore_writes {
                        for (x, y) in [(8, 11), (12, 17), (24, 48), (50, 61)] {
                            s.o0[a][x..y].copy_from_slice(&p.0[x..y]);
                        }
                    }
                    Err(HidError::NotReady)
                }
                84 => {
                    if !s.ignore_writes {
                        let mut r = p.0;
                        r[0] = 0xD4;
                        s.o1[a] = r;
                    }
                    Err(HidError::NotReady)
                }
                c => Err(HidError::Hid(format!("sahte: bilinmeyen komut {c}"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use apex_proto::safety::WRITE_ALLOWED;

    fn profile() -> Profile {
        Profile {
            name: "Oyun".into(),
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

    fn apply0(l: &FakeMouse, p: &Profile, slot: u8) -> Result<ApplyOutcome, MouseError> {
        apply_want(
            l,
            slot,
            &Want::from_profile(p),
            Duration::ZERO,
            &mut |_, _| Ok(()),
        )
    }

    #[test]
    fn apply_profile_with_empty_keys_restores_original_matrix_only_when_known() {
        let orig = {
            let mut o = [[0u8; 4]; 6];
            o.copy_from_slice(&default_matrix()[..6]);
            o
        };
        let dirty = |m: &FakeMouse| m.0.borrow_mut().keys[1][3] = [1, 0, 0xF3, 0];
        let p = Profile {
            name: "Oyun".into(),
            ..profile()
        };
        // Yedekte yuvanın özgün matrisi var: yalnızca farklı giriş yazılır.
        let m = FakeMouse::new();
        dirty(&m);
        let mut rec = |_: u8, _: &[u8; 64]| Ok(());
        let h = &mut KeyHooks::new(&mut rec, Some(orig));
        apply_profile(&m, &p, 1, Duration::ZERO, &mut |_, _| Ok(()), h).unwrap();
        assert_eq!(m.0.borrow().key_writes, vec![(1, 3, [1, 0, 0xF4, 0])]);
        assert_eq!(m.0.borrow().keys[1], default_matrix());
        // Yedekte yok: tuşlara hiç dokunulmaz (208 bile okunmaz).
        let m = FakeMouse::new();
        dirty(&m);
        let mut rec = |_: u8, _: &[u8; 64]| Ok(());
        let h = &mut KeyHooks::new(&mut rec, None);
        apply_profile(&m, &p, 1, Duration::ZERO, &mut |_, _| Ok(()), h).unwrap();
        assert!(m.0.borrow().key_writes.is_empty());
        assert!(m.0.borrow().log.iter().all(|(c, _)| *c != 208));
        assert_eq!(m.0.borrow().keys[1][3], [1, 0, 0xF3, 0]);
    }

    #[test]
    fn keys_empty_profile_returns_to_original_matrix_with_known_non_editable_kinds() {
        let mut orig = [[0u8; 4]; 6];
        orig.copy_from_slice(&default_matrix()[..6]);
        orig[2] = [9, 1, 0, 0]; // özgün makro girişi
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[1][3] = [1, 0, 0xF3, 0];
        m.0.borrow_mut().keys[1][2] = [0, 0, 0, 0];
        let p = Profile {
            name: "Oyun".into(),
            ..profile()
        };
        let mut rec = |_: u8, _: &[u8; 64]| Ok(());
        let mut h = KeyHooks::new(&mut rec, Some(orig));
        apply_profile(&m, &p, 1, Duration::ZERO, &mut |_, _| Ok(()), &mut h).unwrap();
        assert!(h.warnings.is_empty(), "{:?}", h.warnings);
        assert_eq!(m.0.borrow().keys[1][2], [9, 1, 0, 0]);
        assert_eq!(m.0.borrow().keys[1][3], [1, 0, 0xF4, 0]);
    }

    #[test]
    fn keys_empty_profile_matrix_read_error_is_a_warning_not_a_failure() {
        let orig = {
            let mut o = [[0u8; 4]; 6];
            o.copy_from_slice(&default_matrix()[..6]);
            o
        };
        // Yuva 1'in 208 cevabı bozuk (geçersiz): ayarlar yine uygulanır, profil başarısız sayılmaz.
        let m = FakeMouse::new();
        m.0.borrow_mut().keys[1] = [[0; 4]; 16];
        let p = Profile {
            name: "Oyun".into(),
            ..profile()
        };
        let mut rec = |_: u8, _: &[u8; 64]| Ok(());
        let mut h = KeyHooks::new(&mut rec, Some(orig));
        let r = apply_profile(&m, &p, 1, Duration::ZERO, &mut |_, _| Ok(()), &mut h);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(h.warnings.len(), 1, "{:?}", h.warnings);
        assert!(h.warnings[0].contains("özgün tuş matrisine dönülemedi"));
        assert!(m.0.borrow().key_writes.is_empty());
        // Kullanıcının kendi `keys` listesi bozuksa yine hata (uyarı değil).
        let mut p2 = p.clone();
        p2.keys = vec!["xx".into(); 6];
        let mut h = KeyHooks::new(&mut rec, Some(orig));
        assert!(apply_profile(&m, &p2, 1, Duration::ZERO, &mut |_, _| Ok(()), &mut h).is_err());
    }

    #[test]
    fn apply_profile_writes_keys_after_options_and_skips_when_empty() {
        let m = FakeMouse::new();
        let mut p = profile();
        // Tuşsuz profil: 208/80 hiç gönderilmez.
        apply_profile(
            &m,
            &p,
            0,
            Duration::ZERO,
            &mut |_, _| Ok(()),
            &mut KeyHooks::new(&mut |_, _| Ok(()), None),
        )
        .unwrap();
        assert!(m.0.borrow().log.iter().all(|(c, _)| *c != 80 && *c != 208));
        // Tuşlu profil: ayar farkı + tek tuş yazımı, ikisi de sayılır.
        p.angle_snap = true;
        p.keys = [
            "01 00 F0 00",
            "01 00 F1 00",
            "01 00 F2 00",
            "01 00 F3 00",
            "01 00 F3 00",
            "14 00 00 00",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            apply_profile(
                &m,
                &p,
                0,
                Duration::ZERO,
                &mut |_, _| Ok(()),
                &mut KeyHooks::new(&mut |_, _| Ok(()), None)
            ),
            Ok(ApplyOutcome::Written { packets: 2 })
        );
        assert_eq!(m.sets(), vec![83, 80]);
        assert_eq!(m.0.borrow().keys[0][3], [1, 0, 0xF3, 0]);
        // Aynı profil yeniden: hiçbir şey yazılmaz.
        assert_eq!(
            apply_profile(
                &m,
                &p,
                0,
                Duration::ZERO,
                &mut |_, _| Ok(()),
                &mut KeyHooks::new(&mut |_, _| Ok(()), None)
            ),
            Ok(ApplyOutcome::Unchanged)
        );
        // Geçersiz tuş listesi aygıta dokunmadan reddedilir.
        let m2 = FakeMouse::new();
        p.keys.pop();
        assert!(apply_profile(
            &m2,
            &p,
            0,
            Duration::ZERO,
            &mut |_, _| Ok(()),
            &mut KeyHooks::new(&mut |_, _| Ok(()), None)
        )
        .is_err());
        assert_eq!(m2.calls(), 0);
    }

    #[test]
    fn apply_same_settings_sends_nothing() {
        let m = FakeMouse::new();
        assert_eq!(apply0(&m, &profile(), 0), Ok(ApplyOutcome::Unchanged));
        assert!(m.sets().is_empty());
        assert!(m.calls() >= 2, "211 ve 212 okunmalı");
        assert!(m
            .0
            .borrow()
            .log
            .iter()
            .all(|(c, mode)| [211, 212].contains(c) && *mode == SafetyMode::ReadOnly));
    }

    #[test]
    fn apply_dpi_change_sends_only_84() {
        let m = FakeMouse::new();
        let mut p = profile();
        p.dpi_stages = vec![400, 800, 1600, 3200];
        p.active_stage = 2;
        assert_eq!(apply0(&m, &p, 0), Ok(ApplyOutcome::Written { packets: 1 }));
        assert_eq!(m.sets(), vec![84]);
        let (back, _, _) = read_profile(&m).unwrap();
        assert_eq!(back.dpi_stages, vec![400, 800, 1600, 3200]);
        assert_eq!(back.active_stage, 2);
    }

    #[test]
    fn apply_rate_change_sends_only_83() {
        let m = FakeMouse::new();
        let mut p = profile();
        p.report_rate_hz = 4000;
        p.debounce_ms = 8;
        p.angle_snap = true;
        assert_eq!(apply0(&m, &p, 0), Ok(ApplyOutcome::Written { packets: 1 }));
        assert_eq!(m.sets(), vec![83]);
        let (back, _, _) = read_profile(&m).unwrap();
        assert_eq!(
            (back.report_rate_hz, back.debounce_ms, back.angle_snap),
            (4000, 8, true)
        );
    }

    #[test]
    fn sleep_written_and_verified() {
        let m = FakeMouse::new();
        let before = m.0.borrow().o0[0];
        let mut p = profile();
        p.sleep_s = Some(90);
        assert_eq!(apply0(&m, &p, 0), Ok(ApplyOutcome::Written { packets: 1 }));
        assert_eq!(m.sets(), vec![83]);
        let (back, raw, _) = read_profile(&m).unwrap();
        assert_eq!(back.sleep_s, Some(90));
        assert_eq!(raw[44..46], 90u16.to_le_bytes());
        // Öteki uyku alanları ve bilinen baytlar okunan değerden aynen korunur.
        for i in (8..44).chain(46..61) {
            assert_eq!(raw[i], before[i], "[{i}]");
        }
        // Aynı değer tekrar: SET yok.
        assert_eq!(apply0(&m, &p, 0), Ok(ApplyOutcome::Unchanged));
        assert_eq!(m.sets(), vec![83]);
        // Tavan aşımı hiçbir şey göndermeden reddedilir.
        let m = FakeMouse::new();
        p.sleep_s = Some(3601);
        assert!(matches!(apply0(&m, &p, 0), Err(MouseError::Failed(_))));
        assert_eq!(m.calls(), 0);
        // Yazma yutulursa geri okuma hatası verir.
        let m = FakeMouse::new();
        m.0.borrow_mut().ignore_writes = true;
        p.sleep_s = Some(60);
        assert!(
            matches!(apply0(&m, &p, 0), Err(MouseError::Failed(s)) if s.contains("doğrulanamadı"))
        );
    }

    #[test]
    fn sleep_none_leaves_sleep_bytes_untouched() {
        let m = FakeMouse::new();
        let before = m.0.borrow().o0[0];
        let mut p = profile();
        p.report_rate_hz = 2000;
        assert_eq!(p.sleep_s, None);
        assert_eq!(apply0(&m, &p, 0), Ok(ApplyOutcome::Written { packets: 1 }));
        let raw = m.0.borrow().o0[0];
        assert_eq!(raw[40..48], before[40..48]);
        assert_eq!(read_profile(&m).unwrap().0.sleep_s, Some(300));
    }

    #[test]
    fn apply_verifies_readback() {
        let m = FakeMouse::new();
        m.0.borrow_mut().ignore_writes = true;
        let mut p = profile();
        p.report_rate_hz = 2000;
        let e = apply0(&m, &p, 0).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(s) if s.contains("doğrulanamadı")),
            "{e}"
        );
        // Yeniden deneme yok: tek SET.
        assert_eq!(m.sets(), vec![83]);
    }

    #[test]
    fn apply_never_sends_outside_allowlist() {
        let m = FakeMouse::new();
        let mut p = profile();
        p.report_rate_hz = 250;
        p.debounce_ms = 10;
        p.lift_cutoff = 2;
        p.angle_snap = true;
        p.dpi_stages = vec![500, 5000];
        p.active_stage = 1;
        // Yuva 1'e geç + her şeyi değiştir, sonra yuva 0'a dön.
        apply0(&m, &p, 1).unwrap();
        apply0(&m, &profile(), 0).unwrap();
        let log = m.0.borrow().log.clone();
        assert!(!log.is_empty());
        for (c, mode) in log {
            if c & 0x80 == 0 {
                assert!(WRITE_ALLOWED.contains(&c), "SET {c} izin listesinde değil");
                assert_eq!(mode, SafetyMode::Write);
            } else {
                assert!([211, 212].contains(&c), "beklenmeyen okuma {c}");
                assert_eq!(mode, SafetyMode::ReadOnly);
            }
        }
    }

    #[test]
    fn apply_switches_slot_first_and_back_is_single_set() {
        let m = FakeMouse::new();
        // Yuva 1'in kendi ayarı (500 Hz, 1200/2400) zaten istenen: yalnızca yuva değişir.
        let want1 = Profile {
            name: "Oyun".into(),
            dpi_stages: vec![1200, 2400],
            active_stage: 0,
            report_rate_hz: 500,
            debounce_ms: 4,
            lift_cutoff: 1,
            angle_snap: false,
            sleep_s: None,
            keys: Vec::new(),
        };
        assert_eq!(
            apply0(&m, &want1, 1),
            Ok(ApplyOutcome::Written { packets: 1 })
        );
        assert_eq!(m.sets(), vec![5]);
        assert_eq!(m.0.borrow().active, 1);
        // Varsayılana dönüş: tek set_profile(0).
        assert_eq!(
            apply0(&m, &profile(), 0),
            Ok(ApplyOutcome::Written { packets: 1 })
        );
        assert_eq!(m.sets(), vec![5, 5]);
        assert_eq!(m.0.borrow().active, 0);
    }

    #[test]
    fn apply_clamps_lift_and_rejects_invalid_before_any_io() {
        let m = FakeMouse::new();
        let mut p = profile();
        p.lift_cutoff = 99;
        apply0(&m, &p, 0).unwrap();
        assert_eq!(read_profile(&m).unwrap().0.lift_cutoff, 10);

        let m = FakeMouse::new();
        for bad in [
            Profile {
                dpi_stages: vec![],
                ..profile()
            },
            Profile {
                dpi_stages: vec![825],
                ..profile()
            },
            Profile {
                dpi_stages: vec![800; 9],
                ..profile()
            },
            Profile {
                active_stage: 3,
                ..profile()
            },
            Profile {
                report_rate_hz: 3000,
                ..profile()
            },
        ] {
            assert!(matches!(apply0(&m, &bad, 1), Err(MouseError::Failed(_))));
        }
        assert_eq!(m.calls(), 0, "geçersiz profil aygıta hiç dokunmamalı");
    }

    #[test]
    fn apply_asleep_reports_asleep_without_writing() {
        let m = FakeMouse::new();
        m.set_asleep(true);
        assert_eq!(apply0(&m, &profile(), 1), Err(MouseError::Asleep));
        assert!(m.sets().is_empty());
        assert_eq!(m.calls(), 1, "tek hızlı varlık sorgusu");
    }

    #[test]
    fn read_212_rejects_wrong_slot_echo() {
        let m = FakeMouse::new();
        m.0.borrow_mut().o1[1] = reply_212(&[800], 0);
        // Sahte cevabın [1]'ini isteğe göre yazar; elle bozmak için ham cevabı sabitleyen bağlantı.
        struct Shifted(FakeMouse);
        impl MouseLink for Shifted {
            fn query(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
                let mut r = self.0.query(p, mode)?;
                if p.cmd() == 212 {
                    r[1] = 0;
                }
                Ok(r)
            }
        }
        let e = read_212(&Shifted(m), 1).unwrap_err();
        assert!(
            matches!(&e, MouseError::Failed(s) if s.contains("yanlış yuva")),
            "{e}"
        );
    }

    #[test]
    fn guard_blocks_every_set_when_driver_appears_mid_apply() {
        use std::cell::Cell;
        use std::rc::Rc;
        let inner = Rc::new(Cell::new(0u32));
        let fake = Rc::new(FakeMouse::new());
        // Her Write denetiminde sayaç artar; ikinci SET'te sürücü "açılır".
        let c = inner.clone();
        let link = GuardedLink::new(
            Box::new(fake.clone()),
            Box::new(move || {
                c.set(c.get() + 1);
                c.get() >= 2
            }),
        );
        let mut p = profile();
        p.report_rate_hz = 250;
        p.dpi_stages = vec![500, 5000];
        let r = apply_want(
            &link,
            0,
            &Want::from_profile(&p),
            Duration::ZERO,
            &mut |_, _| Ok(()),
        );
        assert_eq!(r, Err(MouseError::Driver));
        assert_eq!(inner.get(), 2, "ikinci SET denetimde durdu");
        assert_eq!(fake.sets().len(), 1, "yalnızca ilk SET aygıta ulaştı");
    }

    #[test]
    fn wired_rate_clamped_to_1000() {
        let wired = WiredFake {
            mouse: std::rc::Rc::new(FakeMouse::new()),
            write: true,
        };
        let apply1 = |l: &dyn MouseLink, hz: u32| {
            let mut p = profile();
            p.report_rate_hz = hz;
            apply_profile(
                l,
                &p,
                1,
                Duration::ZERO,
                &mut |_, _| Ok(()),
                &mut KeyHooks::new(&mut |_, _| Ok(()), None),
            )
        };
        // 8000 Hz istendi: kablolu bağlantıda 1000 Hz yazılır; aynı istek yeniden fark çıkarmaz.
        apply1(&wired, 8000).unwrap();
        assert_eq!(wired.mouse.0.borrow().o0[1][9], rate_code(1000).unwrap());
        assert_eq!(apply1(&wired, 8000), Ok(ApplyOutcome::Unchanged));
        // Sınırın altındaki hız aynen yazılır.
        apply1(&wired, 250).unwrap();
        assert_eq!(wired.mouse.0.borrow().o0[1][9], rate_code(250).unwrap());
        // Sınırsız bağlantıda (alıcı) 8000 Hz olduğu gibi yazılır.
        let dongle = FakeMouse::new();
        apply1(&dongle, 8000).unwrap();
        assert_eq!(dongle.0.borrow().o0[1][9], rate_code(8000).unwrap());
    }

    #[test]
    fn echo_checked_flags_stale_reply_with_raw_data() {
        let req = get_request(MOUSE_GET_OPTIONPARAM0, None);
        let mut r = [0u8; 64];
        r[0] = MOUSE_GET_OPTIONPARAM0;
        assert_eq!(echo_checked(&req, r).unwrap(), r);
        r[0] = 0x01;
        match echo_checked(&req, r) {
            Err(HidError::InvalidResponse { expected, got, raw }) => {
                assert_eq!((expected, got, *raw), (MOUSE_GET_OPTIONPARAM0, 0x01, r));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn read_only_link_allows_reads_but_never_writes() {
        let m = ReadOnlyFake(FakeMouse::new());
        assert!(read_profile(&m).is_ok());
        let before = m.0.calls();
        let mut p = profile();
        p.report_rate_hz = 250;
        let e = apply_want(
            &m,
            1,
            &Want::from_profile(&p),
            Duration::ZERO,
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(e, MouseError::Failed(WIRED_WRITE_MSG.into()));
        assert_eq!(m.0.calls(), before, "yazma reddi aygıta dokunmadan");
        assert!(m.0.sets().is_empty());
    }

    #[test]
    fn observer_sees_untouched_211_after_slot_switch_before_set_83() {
        let m = FakeMouse::new();
        let mut seen = Vec::new();
        let mut p = profile();
        p.report_rate_hz = 4000;
        p.dpi_stages = vec![1200, 2400];
        let r = apply_want(
            &m,
            1,
            &Want::from_profile(&p),
            Duration::ZERO,
            &mut |s, raw| {
                // Gözlem anında yalnızca SET 5 gitmiş olmalı.
                assert_eq!(m.sets(), vec![5]);
                seen.push((s, raw[8], raw[9]));
                Ok(())
            },
        );
        assert!(r.is_ok());
        // Yuva 1'in özgün hızı (500 Hz, kod 2).
        assert_eq!(seen, vec![(1, 1, 2)]);
    }

    #[test]
    fn sparse_live_212_reads_noops_and_preserves_gaps_xy_and_rgb() {
        let m = FakeMouse::new();
        {
            let mut s = m.0.borrow_mut();
            let mut live = reply_212(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
            // Slot 2'de bağımsız Y (1200) ve gerçek fabrika renkleri.
            live[28..30].copy_from_slice(&1200u16.to_le_bytes());
            for (i, rgb) in apex_proto::DEFAULT_STAGE_COLORS.into_iter().enumerate() {
                live[40 + 3 * i..43 + 3 * i].copy_from_slice(&rgb);
            }
            s.o0[0] = reply_211(1000, 6, 1, false);
            s.o1[0] = live;
        }
        let (mut p, _, _) = read_profile(&m).unwrap();
        assert_eq!(p.dpi_stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(p.active_stage, 2);
        m.0.borrow_mut().log.clear();

        // Değişiklik yok: hiçbir SET paketi gitmez.
        let out = apply_want(&m, 0, &Want::from_profile(&p), Duration::ZERO, &mut |_, _| Ok(())).unwrap();
        assert_eq!(out, ApplyOutcome::Unchanged);
        assert!(m.sets().is_empty());

        // Yalnızca tarama hızı değişimi: SET 83 gider, SET 84 gitmez, 212 dokunulmadan kalır.
        p.report_rate_hz = 2000;
        let out = apply_want(&m, 0, &Want::from_profile(&p), Duration::ZERO, &mut |_, _| Ok(())).unwrap();
        assert_eq!(out, ApplyOutcome::Written { packets: 1 });
        assert_eq!(m.sets(), vec![83]);

        // Tek kademe (yuva 1: 800 -> 900) değişimi: 0 boşluklar, yuva 2'nin bağımsız Y=1200'ü ve RGB korunur.
        m.0.borrow_mut().log.clear();
        p.dpi_stages[1] = 900;
        let out = apply_want(&m, 0, &Want::from_profile(&p), Duration::ZERO, &mut |_, _| Ok(())).unwrap();
        assert_eq!(out, ApplyOutcome::Written { packets: 1 });
        assert_eq!(m.sets(), vec![84]);
        let (_, d) = read_212(&m, 0).unwrap();
        assert_eq!(d.stages, vec![0, 900, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(d.stages_y, vec![0, 900, 1200, 0, 0, 0, 0, 0]);
        assert_eq!(d.colors, apex_proto::DEFAULT_STAGE_COLORS);

        // 0 boşluğa işaret eden etkin kademe ya da tamamı 0 liste yazılmadan reddedilir.
        p.active_stage = 0;
        assert!(apply_want(&m, 0, &Want::from_profile(&p), Duration::ZERO, &mut |_, _| Ok(())).is_err());
        p.dpi_stages = vec![0; 8];
        assert!(apply_want(&m, 0, &Want::from_profile(&p), Duration::ZERO, &mut |_, _| Ok(())).is_err());
    }
}
