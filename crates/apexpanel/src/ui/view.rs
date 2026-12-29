//! Slint'siz görünüm mantığı: bağlantı kutusu, üst bant, durum satırı ve Genel bakış türetmeleri.

use super::client::ClientError;
use super::model::{round_dpi, DPI_MAX, DPI_MIN};
use crate::config::Config;
use crate::ipc::StatusData;

/// Kenar çubuğu bağlantı kutusu ve Genel bakış kartları için türetilmiş bağlantı görünümü.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnView {
    pub connected: bool,
    pub stand: bool,
    pub title: String,
    pub detail: String,
    pub link: String,
    pub battery: Option<u8>,
    pub overview_sub: String,
}

/// Durum cevabından kenar çubuğu ve Genel bakış için metin ve bayrakları türetir.
pub fn conn_view(r: &Result<StatusData, ClientError>) -> ConnView {
    use crate::i18n::{locale, pick, Locale};
    let absent_sub = pick(
        "Mouse not found. Make sure the receiver is plugged in.",
        "未检测到鼠标，请确认无线接收底座已插好。",
        "Fare bulunamadı. Alıcının takılı olduğundan emin olun.",
    );
    match r {
        Err(ClientError::NoServer) => ConnView {
            connected: false,
            stand: false,
            title: pick("Disconnected", "未连接", "Bağlı değil").into(),
            detail: pick(
                "Background service is not running",
                "后台服务未运行",
                "Arka plan hizmeti çalışmıyor",
            )
            .into(),
            link: "—".into(),
            battery: None,
            overview_sub: pick(
                "Background service is not running. Start it from the Application page.",
                "后台服务未运行，请前往“应用设置”页面启动。",
                "Arka plan hizmeti çalışmıyor. Uygulama sayfasından başlatın.",
            )
            .into(),
        },
        Err(e) => ConnView {
            connected: false,
            stand: false,
            title: pick("Disconnected", "未连接", "Bağlı değil").into(),
            detail: e.to_string(),
            link: "—".into(),
            battery: None,
            overview_sub: absent_sub.into(),
        },
        Ok(st) if st.driver_conflict => ConnView {
            connected: false,
            stand: false,
            title: pick("Writes paused", "已暂停写入", "Yazma durduruldu").into(),
            detail: pick(
                "Official Ajazz app is open",
                "黑爵官方驱动已打开",
                "Orijinal Ajazz programı açık",
            )
            .into(),
            link: "—".into(),
            battery: None,
            overview_sub: pick(
                "Official Ajazz app is open; writes are paused.",
                "黑爵官方驱动正在运行，已暂停设备写入。",
                "Orijinal Ajazz programı açık; yazma durduruldu.",
            )
            .into(),
        },
        Ok(st) if !st.connected => ConnView {
            connected: false,
            stand: false,
            title: pick("Disconnected", "未连接", "Bağlı değil").into(),
            detail: pick(
                "Plug in the mouse or receiver",
                "请连接鼠标或无线接收底座",
                "Fareyi ya da alıcıyı takın",
            )
            .into(),
            link: "—".into(),
            battery: None,
            overview_sub: absent_sub.into(),
        },
        Ok(st) => {
            let title = if st.read_failed {
                pick("Read error", "读取异常", "Okuma hatası")
            } else if st.mouse_awake {
                pick("Connected", "已连接", "Bağlı")
            } else {
                pick("Mouse asleep", "鼠标休眠中", "Fare uyuyor")
            };
            let detail = match (locale(), st.battery) {
                (Locale::En, Some(b)) => format!("AJ159 APEX · Battery {b}%"),
                (Locale::ZhCn, Some(b)) => format!("AJ159 APEX · 电量 {b}%"),
                (Locale::Tr, Some(b)) => format!("AJ159 APEX · Pil %{b}"),
                (_, None) => "AJ159 APEX".into(),
            };
            let link = match st.via_receiver {
                Some(true) => pick("Wireless · 2.4G", "无线 · 2.4G", "Kablosuz · 2.4G"),
                Some(false) => pick("Wired", "有线连接", "Kablolu"),
                None => "—",
            };
            let overview_sub = if st.read_failed {
                pick(
                    "Connected, but mouse settings could not be read.",
                    "已连接，但无法解析鼠标返回的参数。",
                    "Bağlı, ancak fare ayarları okunamadı.",
                )
            } else if st.mouse_awake {
                pick(
                    "AJ159 APEX connected and ready.",
                    "AJ159 APEX 已连接并就绪。",
                    "AJ159 APEX bağlı ve hazır.",
                )
            } else {
                pick(
                    "AJ159 APEX is asleep; move the mouse to wake it.",
                    "AJ159 APEX 处于休眠状态，移动鼠标即可唤醒。",
                    "AJ159 APEX uyuyor; hareket ettirince uyanır.",
                )
            };
            ConnView {
                connected: true,
                stand: st.via_receiver.unwrap_or(true),
                title: title.into(),
                detail,
                link: link.into(),
                battery: st.battery,
                overview_sub: overview_sub.into(),
            }
        }
    }
}

/// Üst bilgi/hata bandının görünümü (`kind`: 0 yok, 1 bilgi, 2 hata).
#[derive(Debug, Clone, PartialEq)]
pub struct BannerView {
    pub text: String,
    pub kind: i32,
    pub retry: bool,
}

/// Başarılı kayıttan sonra üst bandın yeni hali; `None` = mevcut bant korunur.
/// Yalnızca "yeniden dene"li eski hata bandı temizlenir, ilgisiz bilgi bandı silinmez;
/// uyarı varsa yeni bilgi bandı her zaman onun yerine geçer.
pub fn banner_after_save(
    current: &(String, bool, bool),
    warnings: &[String],
) -> Option<(String, bool, bool)> {
    if !warnings.is_empty() {
        let joined = warnings.join(" · ");
        let msg = match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Saved. {joined}"),
            crate::i18n::Locale::ZhCn => format!("已保存。{joined}"),
            crate::i18n::Locale::Tr => format!("Kaydedildi. {joined}"),
        };
        return Some((msg, false, false));
    }
    (current.1 && current.2).then_some((String::new(), false, false))
}

/// Hub durumu değiştiyse (hata aynı metne dönse bile) önceki "Kapat" susturması geçersizdir.
pub fn dismissed_hub_after(changed: bool, current: Option<String>) -> Option<String> {
    if changed {
        None
    } else {
        current
    }
}

/// Önce kullanıcıya yönelik bilgi/hata iletisini, o boşsa kapatılmamış hub hatasını seçer.
pub fn banner_view(
    info: &str,
    info_error: bool,
    info_retry: bool,
    hub_error: Option<&str>,
    dismissed_hub: Option<&str>,
) -> BannerView {
    if !info.is_empty() {
        return BannerView {
            text: info.to_string(),
            kind: if info_error { 2 } else { 1 },
            retry: info_retry,
        };
    }
    if let Some(err) = hub_error.filter(|e| !e.is_empty()) {
        if dismissed_hub != Some(err) {
            return BannerView {
                text: err.to_string(),
                kind: 2,
                retry: true,
            };
        }
    }
    BannerView {
        text: String::new(),
        kind: 0,
        retry: false,
    }
}

/// Ayar uygulama/kaydetme durumu.
#[derive(Debug, Clone, PartialEq)]
pub enum Apply {
    Idle,
    Pending,
    Applied { hour: u8, minute: u8 },
    Unsaved,
    Failed,
    Blocked(String),
}

/// "Yeniden dene"nin ne yapacağı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAction {
    AutoSave,
    Save,
    ApplyProfile,
    None,
}

/// Yeniden deneme sırası: bekleyen otomatik kayıt, kaydedilmemiş ekran değişikliği
/// (yalnız `SetConfig`, stand flash'ına yazılmaz), hub hatası (profili yeniden uygular);
/// hiçbiri yoksa cihaza istek gönderilmez.
pub fn retry_action(has_auto_save: bool, screen_unsaved: bool, hub_error: bool) -> RetryAction {
    if has_auto_save {
        RetryAction::AutoSave
    } else if screen_unsaved {
        RetryAction::Save
    } else if hub_error {
        RetryAction::ApplyProfile
    } else {
        RetryAction::None
    }
}

/// Ekran tuvali senkronu: `dirty` her zaman `cfg != saved`'dan yeniden hesaplanır; ekran
/// değişikliği kalmadıysa `Unsaved` → `Idle`. Dönen `Option<Apply>` `None` ise durum
/// satırı değişmez; süren ya da engelli durumlar korunur.
pub fn screen_sync(
    cfg: &Config,
    saved: &Config,
    current: &Apply,
    saving: bool,
) -> (bool, Option<Apply>) {
    let dirty = cfg != saved;
    let screen_unsaved = cfg.screen != saved.screen;
    let next = if saving || matches!(current, Apply::Pending | Apply::Failed | Apply::Blocked(_)) {
        None
    } else if screen_unsaved {
        (current != &Apply::Unsaved).then_some(Apply::Unsaved)
    } else if matches!(current, Apply::Unsaved) {
        Some(Apply::Idle)
    } else {
        None
    };
    (dirty, next)
}

/// Alt durum satırının görünümü (`kind`: 0 muted, 1 ok, 2 hata; `save`: Kaydet mi Yeniden dene mi).
#[derive(Debug, Clone, PartialEq)]
pub struct StatusView {
    pub text: String,
    pub kind: i32,
    pub actions: bool,
    pub save: bool,
}

/// Uygulama durumu ve bağlantı bilgisinden alt durum satırını türetir. `detail_above`
/// üstte bir hata ayrıntısı bandı görünüp görünmediğidir.
pub fn status_view(apply: &Apply, connected: bool, detail_above: bool) -> StatusView {
    use crate::i18n::{locale, pick, Locale};
    match apply {
        Apply::Pending => StatusView {
            text: pick("Applying…", "正在应用…", "Uygulanıyor…").into(),
            kind: 0,
            actions: false,
            save: false,
        },
        Apply::Unsaved => StatusView {
            text: pick(
                "Unsaved screen changes · Saved when sent to dock",
                "有未保存的屏幕修改 · 发送到底座时自动保存",
                "Kaydedilmemiş ekran değişikliği · Standa gönderince kaydedilir",
            )
            .into(),
            kind: 0,
            actions: true,
            save: true,
        },
        Apply::Failed if detail_above => StatusView {
            text: pick(
                "⚠ Could not apply — details above",
                "⚠ 未能应用 — 详情见上方提示",
                "⚠ Uygulanamadı — ayrıntı üstte",
            )
            .into(),
            kind: 2,
            actions: true,
            save: false,
        },
        Apply::Failed => StatusView {
            text: pick("⚠ Could not apply", "⚠ 未能应用", "⚠ Uygulanamadı").into(),
            kind: 2,
            actions: true,
            save: false,
        },
        Apply::Blocked(why) => StatusView {
            text: why.clone(),
            kind: 2,
            actions: true,
            save: false,
        },
        Apply::Applied { hour, minute } if connected => StatusView {
            text: match locale() {
                Locale::En => format!("✓ Applied · {hour:02}:{minute:02}"),
                Locale::ZhCn => format!("✓ 已应用 · {hour:02}:{minute:02}"),
                Locale::Tr => format!("✓ Uygulandı · {hour:02}:{minute:02}"),
            },
            kind: 1,
            actions: false,
            save: false,
        },
        Apply::Idle if connected => StatusView {
            text: String::new(),
            kind: 0,
            actions: false,
            save: false,
        },
        Apply::Idle | Apply::Applied { .. } => StatusView {
            text: pick(
                "Disconnected · changes are saved and applied when the mouse connects",
                "鼠标未连接 · 修改已保存，连接后自动应用",
                "Bağlı değil · değişiklikler kaydedilir, fare bağlanınca uygulanır",
            )
            .into(),
            kind: 0,
            actions: false,
            save: false,
        },
    }
}

/// Pil yüzdesine göre renk düzeyi: 0 ok, 1 warn (≤%20), 2 danger (≤%10).
pub fn battery_level(pct: Option<u8>) -> i32 {
    match pct {
        Some(p) if p <= 10 => 2,
        Some(p) if p <= 20 => 1,
        _ => 0,
    }
}

/// Genel bakışta gösterilecek en çok `max` profilin dizinleri; etkin profil ilk `max` dışında
/// kalıyorsa son sıraya alınarak görünür tutulur.
pub fn overview_profiles(names: &[String], active: &str, max: usize) -> Vec<usize> {
    if max == 0 || names.is_empty() {
        return Vec::new();
    }
    let mut idxs: Vec<usize> = (0..names.len().min(max)).collect();
    if !active.is_empty() && names.len() > max {
        if let Some(pos) = names.iter().position(|n| n == active) {
            if pos >= max {
                idxs[max - 1] = pos;
            }
        }
    }
    idxs
}

/// Ekran sayfasının 3 adımlı akış durumu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Steps {
    /// Adım 1 başlık durumu: 1 vurgulu, 2 bitti, 3 soluk.
    pub step1: i32,
    pub step2_enabled: bool,
    pub send_enabled: bool,
}

/// Ekran adımlarının etkinliğini türetir.
pub fn screen_steps(ready: bool, has_media: bool, is_gif: bool, stand: bool, busy: bool) -> Steps {
    Steps {
        step1: if !ready {
            3
        } else if has_media {
            2
        } else {
            1
        },
        step2_enabled: ready && has_media && !is_gif && !busy,
        send_enabled: ready && has_media && stand && !busy,
    }
}

/// Süre metni: 60 sn altı "yaklaşık N saniye", üstü en yakın yarım dakikaya yuvarlanır
/// ("yaklaşık 3,5 dakika").
pub fn duration_text(ms: u64) -> String {
    use crate::i18n::{locale, Locale};
    if ms < 60_000 {
        let secs = ((ms + 500) / 1000).max(1);
        match locale() {
            Locale::En => format!("about {secs} sec"),
            Locale::ZhCn => format!("约 {secs} 秒"),
            Locale::Tr => format!("yaklaşık {secs} saniye"),
        }
    } else {
        let halves = (ms + 15_000) / 30_000;
        let whole = halves / 2;
        if halves.is_multiple_of(2) {
            match locale() {
                Locale::En => format!("about {whole} min"),
                Locale::ZhCn => format!("约 {whole} 分钟"),
                Locale::Tr => format!("yaklaşık {whole} dakika"),
            }
        } else {
            match locale() {
                Locale::En => format!("about {whole}.5 min"),
                Locale::ZhCn => format!("约 {whole}.5 分钟"),
                Locale::Tr => format!("yaklaşık {whole},5 dakika"),
            }
        }
    }
}

/// Gönderim sürerken kalan süre (ms): geçen gerçek süre ve yüzdeden. %3'ten önce,
/// %100'de ya da başlangıç bilinmiyorsa `None`.
pub fn remaining_ms(elapsed_ms: u64, percent: u8) -> Option<u64> {
    if !(3..100).contains(&percent) {
        return None;
    }
    let pct = u128::from(percent);
    let rem = u128::from(elapsed_ms) * (100 - pct) / pct;
    Some(rem.min(u128::from(u64::MAX)) as u64)
}

/// Gönder çubuğundaki durum satırını üretmek için gereken girdiler.
pub struct SendIn<'a> {
    pub has_media: bool,
    pub is_gif: bool,
    pub stand: bool,
    pub busy: bool,
    pub erasing: bool,
    pub progress: u8,
    /// Gönderimde kalan süre (ms); başlangıç bilinmiyorsa ya da %3 altındaysa `None`.
    pub remaining_ms: Option<u64>,
    pub result: &'a str,
    pub result_error: bool,
    pub confirm: &'a str,
    pub slot: u8,
    pub slot_filled: bool,
}

/// Gönder çubuğunun durum metnini ve tonunu (0 uyarı, 1 muted, 2 ok, 3 hata, 4 ilerleme) döndürür.
pub fn send_line(i: &SendIn) -> (String, i32) {
    use crate::i18n::{locale, pick, Locale};
    if i.busy {
        let pct = i.progress.min(100);
        let text = if i.erasing {
            match locale() {
                Locale::En => format!("Erasing… {pct}%"),
                Locale::ZhCn => format!("正在清空… {pct}%"),
                Locale::Tr => format!("Siliniyor… %{pct}"),
            }
        } else if let Some(ms) = i.remaining_ms {
            let rem = duration_text(ms);
            match locale() {
                Locale::En => format!("Uploading… {pct}% · {rem} left"),
                Locale::ZhCn => format!("正在上传… {pct}% · 剩余{rem}"),
                Locale::Tr => format!("Yükleniyor… %{pct} · {rem} kaldı"),
            }
        } else {
            match locale() {
                Locale::En => format!("Uploading… {pct}%"),
                Locale::ZhCn => format!("正在上传… {pct}%"),
                Locale::Tr => format!("Yükleniyor… %{pct}"),
            }
        };
        return (text, 4);
    }
    if !i.confirm.is_empty() {
        return (i.confirm.to_string(), 0);
    }
    if !i.result.is_empty() {
        return (i.result.to_string(), if i.result_error { 3 } else { 2 });
    }
    if !i.stand {
        return (
            pick(
                "Dock disconnected; connect it to upload.",
                "底座未连接，连接后即可发送。",
                "Stand bağlı değil; bağlanınca gönderebilirsiniz.",
            )
            .into(),
            1,
        );
    }
    if !i.has_media {
        return (
            pick(
                "Select an image first.",
                "请先选择一张图片或 GIF。",
                "Önce bir resim seçin.",
            )
            .into(),
            1,
        );
    }
    if i.is_gif {
        return (
            pick(
                "The dock holds one GIF slot; uploading replaces the previous GIF.",
                "底座仅有一个 GIF 槽位，发送后将覆盖原有动画。",
                "GIF'in tek bir ekranı var; öncekinin yerine geçer.",
            )
            .into(),
            1,
        );
    }
    let slot1 = i.slot.saturating_add(1);
    if i.slot_filled {
        let text = match locale() {
            Locale::En => format!(
                "⚠ Overwrites slot {slot1}. Dock flash has limited write endurance; avoid frequent uploads."
            ),
            Locale::ZhCn => format!(
                "⚠ 将覆盖槽位 {slot1} 的图片。底座闪存写入寿命有限，请勿频繁上传。"
            ),
            Locale::Tr => {
                let loc = slot_locative(slot1);
                format!(
                    "⚠ Yuva {slot1}{loc} resmin üzerine yazılır. Stand belleği sınırlı yazıma dayanır; sık göndermeyin."
                )
            }
        };
        (text, 0)
    } else {
        let text = match locale() {
            Locale::En => format!(
                "Slot {slot1}: no local preview (device content unknown). Dock flash has limited write endurance; avoid frequent uploads."
            ),
            Locale::ZhCn => format!(
                "槽位 {slot1} 无本地预览（设备已有内容未知）。底座闪存写入寿命有限，请勿频繁上传。"
            ),
            Locale::Tr => format!(
                "Yuva {slot1} için yerel önizleme yok (cihazdaki içerik bilinmiyor). Stand belleği sınırlı yazıma dayanır; sık göndermeyin."
            ),
        };
        (text, 1)
    }
}

/// Türkçe yuva bulunma eki (1–2 → 'deki, 3–5 → 'teki).
pub fn slot_locative(slot1: u8) -> &'static str {
    crate::i18n::turkish_slot_locative(slot1)
}

/// Seçilen resmin boyut ve sığdırma özet metni.
pub fn file_info(w: u32, h: u32, contain: bool) -> String {
    let fit = if contain {
        crate::i18n::pick("fit all", "完整显示", "tamamı sığdırıldı")
    } else {
        crate::i18n::pick("center-cropped", "居中裁剪", "ortadan kırpıldı")
    };
    format!("{w}×{h} · {fit}")
}

/// Parçalı DPI kaydırıcı kırılma noktası (ilk yarı 50–3200, ikinci yarı 3200–42000).
const DPI_MID: u32 = 3200;
const SLIDER_HALF: u32 = 500;
const SLIDER_MAX: i32 = 1000;

/// DPI değerini 0..=1000 kaydırıcı konumuna çevirir (ilk yarı 50–3200, ikinci yarı 3200–42000).
pub fn dpi_to_slider(dpi: u32) -> i32 {
    let d = dpi.clamp(DPI_MIN, DPI_MAX);
    let pos = if d <= DPI_MID {
        let span = DPI_MID - DPI_MIN;
        ((d - DPI_MIN) * SLIDER_HALF + span / 2) / span
    } else {
        let span = DPI_MAX - DPI_MID;
        SLIDER_HALF + ((d - DPI_MID) * SLIDER_HALF + span / 2) / span
    };
    (pos as i32).clamp(0, SLIDER_MAX)
}

/// 0..=1000 kaydırıcı konumunu 50'nin katı ve 50–42000 aralığında DPI değerine çevirir.
pub fn slider_to_dpi(pos: i32) -> u32 {
    let p = pos.clamp(0, SLIDER_MAX) as u32;
    let raw = if p <= SLIDER_HALF {
        DPI_MIN + p * (DPI_MID - DPI_MIN) / SLIDER_HALF
    } else {
        DPI_MID + (p - SLIDER_HALF) * (DPI_MAX - DPI_MID) / SLIDER_HALF
    };
    round_dpi(raw)
}

/// Düzenlenen profil farede etkin olandan farklıysa gösterilecek şerit metni.
pub fn profile_strip(selected: &str, active: &str) -> Option<String> {
    if selected.is_empty() || active.is_empty() || selected == active {
        return None;
    }
    Some(match crate::i18n::locale() {
        crate::i18n::Locale::En => format!("Changes apply to profile '{selected}' only."),
        crate::i18n::Locale::ZhCn => format!("当前修改仅保存到配置“{selected}”。"),
        crate::i18n::Locale::Tr => format!("Yalnız '{selected}' profiline kaydedilir."),
    })
}

/// Profiller sayfasındaki varsayılan profil satırının yardımcı metni.
pub fn default_hint(default: &str) -> String {
    let shown = if default.is_empty() { "—" } else { default };
    match crate::i18n::locale() {
        crate::i18n::Locale::En => format!("Current default profile: {shown}"),
        crate::i18n::Locale::ZhCn => format!("当前默认配置：{shown}"),
        crate::i18n::Locale::Tr => format!("Şu an varsayılan profil: {shown}"),
    }
}

/// Önizleme tuvalinde (128×128) hızlı hizalama konumu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

/// Öğeyi 128×128 tuvalde 4 px kenar payıyla hizalar.
pub fn align_pos(a: Align, w: u16, h: u16) -> (i16, i16) {
    const SIZE: i32 = 128;
    const MARGIN: i32 = 4;
    let (w, h) = (i32::from(w), i32::from(h));
    let (x, y) = match a {
        Align::TopLeft => (MARGIN, MARGIN),
        Align::TopRight => (SIZE - MARGIN - w, MARGIN),
        Align::BottomLeft => (MARGIN, SIZE - MARGIN - h),
        Align::BottomRight => (SIZE - MARGIN - w, SIZE - MARGIN - h),
        Align::Center => ((SIZE - w) / 2, (SIZE - h) / 2),
    };
    (
        x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
        y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::StatusData;
    use crate::ui::client::ClientError;

    fn st(connected: bool, awake: bool, battery: Option<u8>, via: Option<bool>) -> StatusData {
        StatusData {
            connected,
            mouse_awake: awake,
            battery,
            via_receiver: via,
            active_profile: "Ofis".into(),
            ..StatusData::default()
        }
    }

    #[test]
    fn conn_view_without_server() {
        let v = conn_view(&Err(ClientError::NoServer));
        assert!(!v.connected && !v.stand);
        assert_eq!(
            (v.title.as_str(), v.detail.as_str()),
            ("Bağlı değil", "Arka plan hizmeti çalışmıyor")
        );
        assert_eq!((v.link.as_str(), v.battery), ("—", None));
        assert_eq!(
            v.overview_sub,
            "Arka plan hizmeti çalışmıyor. Uygulama sayfasından başlatın."
        );
    }

    #[test]
    fn conn_view_connected_via_receiver() {
        let v = conn_view(&Ok(st(true, true, Some(80), Some(true))));
        assert!(v.connected && v.stand);
        assert_eq!(v.title, "Bağlı");
        assert_eq!(v.detail, "AJ159 APEX · Pil %80");
        assert_eq!(v.link, "Kablosuz · 2.4G");
        assert_eq!(v.overview_sub, "AJ159 APEX bağlı ve hazır.");
    }

    #[test]
    fn conn_view_wired_and_asleep_and_absent() {
        let w = conn_view(&Ok(st(true, true, None, Some(false))));
        assert_eq!(
            (w.link.as_str(), w.stand, w.detail.as_str()),
            ("Kablolu", false, "AJ159 APEX")
        );
        let a = conn_view(&Ok(st(true, false, Some(50), Some(true))));
        assert_eq!((a.title.as_str(), a.connected), ("Fare uyuyor", true));
        let n = conn_view(&Ok(st(false, false, None, Some(false))));
        assert_eq!((n.title.as_str(), n.connected), ("Bağlı değil", false));
        assert_eq!(
            n.overview_sub,
            "Fare bulunamadı. Alıcının takılı olduğundan emin olun."
        );
    }

    #[test]
    fn conn_view_driver_conflict() {
        let mut s = st(false, true, Some(80), Some(true));
        s.driver_conflict = true;
        let v = conn_view(&Ok(s));
        assert_eq!(
            (v.title.as_str(), v.detail.as_str()),
            ("Yazma durduruldu", "Orijinal Ajazz programı açık")
        );
        assert!(!v.connected && !v.stand);
        assert_eq!(
            v.overview_sub,
            "Orijinal Ajazz programı açık; yazma durduruldu."
        );

        // F20: bağlı görünse bile sürücü çakışması varsa connected=false olmalı.
        let mut s2 = st(true, true, Some(80), Some(true));
        s2.driver_conflict = true;
        let v2 = conn_view(&Ok(s2));
        assert_eq!(
            (v2.title.as_str(), v2.detail.as_str()),
            ("Yazma durduruldu", "Orijinal Ajazz programı açık")
        );
        assert!(!v2.connected && !v2.stand);
        assert_eq!(
            v2.overview_sub,
            "Orijinal Ajazz programı açık; yazma durduruldu."
        );
    }

    #[test]
    fn conn_view_old_hub_falls_back() {
        let v = conn_view(&Ok(st(true, true, None, None)));
        assert_eq!((v.link.as_str(), v.stand), ("—", true));
    }

    #[test]
    fn banner_prefers_info_then_undismissed_hub_error() {
        assert_eq!(
            banner_view("Kaydedilemedi: x", true, true, Some("e"), None).kind,
            2
        );
        assert!(banner_view("Kaydedilemedi: x", true, true, None, None).retry);
        assert_eq!(
            banner_view("Yedek geri yüklendi", false, false, None, None).kind,
            1
        );
        // F21: Hub hatası bandında da retry=true.
        let hub = banner_view("", false, false, Some("Yazma doğrulanamadı"), None);
        assert_eq!(
            (hub.text.as_str(), hub.kind, hub.retry),
            ("Yazma doğrulanamadı", 2, true)
        );
        assert_eq!(banner_view("", false, false, Some("e"), Some("e")).kind, 0);
        assert_eq!(banner_view("", false, false, Some("e2"), Some("e")).kind, 2);
        assert_eq!(banner_view("", false, false, Some(""), None).kind, 0);
    }

    #[test]
    fn status_view_texts() {
        assert_eq!(
            status_view(&Apply::Pending, true, false).text,
            "Uygulanıyor…"
        );
        let ok = status_view(
            &Apply::Applied {
                hour: 14,
                minute: 2,
            },
            true,
            false,
        );
        assert_eq!(
            (ok.text.as_str(), ok.kind, ok.actions, ok.save),
            ("✓ Uygulandı · 14:02", 1, false, false)
        );
        let f = status_view(&Apply::Failed, true, true);
        assert_eq!(
            (f.text.as_str(), f.kind, f.actions, f.save),
            ("⚠ Uygulanamadı — ayrıntı üstte", 2, true, false)
        );
        // Bant kapatılınca "ayrıntı üstte" denmez; düğmeler kalır.
        let f_closed = status_view(&Apply::Failed, true, false);
        assert_eq!(
            (
                f_closed.text.as_str(),
                f_closed.kind,
                f_closed.actions,
                f_closed.save
            ),
            ("⚠ Uygulanamadı", 2, true, false)
        );
        let b = status_view(&Apply::Blocked("Henüz profil yok".into()), true, true);
        assert_eq!((b.kind, b.actions, b.save), (2, true, false));
        let off = status_view(&Apply::Applied { hour: 1, minute: 1 }, false, false);
        assert_eq!(
            off.text,
            "Bağlı değil · değişiklikler kaydedilir, fare bağlanınca uygulanır"
        );
        assert_eq!(status_view(&Apply::Idle, true, false).text, "");
        assert_eq!(
            status_view(&Apply::Pending, false, false).text,
            "Uygulanıyor…"
        );

        // F1: Ekran değişikliği kaydedilmemişse bağlıyken ve bağlı değilken kendi metnini korur.
        let u_on = status_view(&Apply::Unsaved, true, false);
        assert_eq!(
            (u_on.text.as_str(), u_on.kind, u_on.actions, u_on.save),
            (
                "Kaydedilmemiş ekran değişikliği · Standa gönderince kaydedilir",
                0,
                true,
                true
            )
        );
        let u_off = status_view(&Apply::Unsaved, false, false);
        assert_eq!(
            (u_off.text.as_str(), u_off.kind, u_off.actions, u_off.save),
            (
                "Kaydedilmemiş ekran değişikliği · Standa gönderince kaydedilir",
                0,
                true,
                true
            )
        );
    }

    #[test]
    fn retry_action_priority() {
        assert_eq!(retry_action(true, true, true), RetryAction::AutoSave);
        assert_eq!(retry_action(true, false, false), RetryAction::AutoSave);
        assert_eq!(retry_action(false, true, true), RetryAction::Save);
        assert_eq!(retry_action(false, true, false), RetryAction::Save);
        assert_eq!(retry_action(false, false, true), RetryAction::ApplyProfile);
        assert_eq!(retry_action(false, false, false), RetryAction::None);
    }

    #[test]
    fn banner_after_save_clears_only_retry_errors() {
        let retry_err = ("Kaydedilemedi: x".to_string(), true, true);
        let info = ("Yedek geri yüklendi".to_string(), false, false);
        let empty = (String::new(), false, false);
        let plain_error = ("Hata".to_string(), true, false);
        assert_eq!(
            banner_after_save(&retry_err, &[]),
            Some((String::new(), false, false))
        );
        assert_eq!(banner_after_save(&info, &[]), None);
        assert_eq!(banner_after_save(&empty, &[]), None);
        assert_eq!(banner_after_save(&plain_error, &[]), None);

        let warnings = vec!["a".to_string(), "b".to_string()];
        let expected = Some(("Kaydedildi. a · b".to_string(), false, false));
        assert_eq!(banner_after_save(&retry_err, &warnings), expected);
        assert_eq!(banner_after_save(&info, &warnings), expected);
        assert_eq!(banner_after_save(&empty, &warnings), expected);
    }

    #[test]
    fn dismissed_hub_resets_on_any_change() {
        assert_eq!(dismissed_hub_after(true, Some("A".into())), None);
        assert_eq!(dismissed_hub_after(true, None), None);
        assert_eq!(
            dismissed_hub_after(false, Some("A".into())),
            Some("A".into())
        );
        assert_eq!(dismissed_hub_after(false, None), None);
    }

    #[test]
    fn screen_sync_recomputes_dirty_and_clears_unsaved_when_reverted() {
        let saved = Config::default();
        let mut edited = saved.clone();
        edited.screen.auto_min_minutes += 1;
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Idle, false),
            (true, Some(Apply::Unsaved))
        );
        assert_eq!(
            screen_sync(&saved, &saved, &Apply::Unsaved, false),
            (false, Some(Apply::Idle))
        );
        let mut non_screen = saved.clone();
        non_screen.switch_delay_ms += 100;
        assert_eq!(
            screen_sync(&non_screen, &saved, &Apply::Idle, false),
            (true, None)
        );
        // Süren ya da engelli durumlar korunur; kayıt sırasında dokunulmaz.
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Pending, false),
            (true, None)
        );
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Failed, false),
            (true, None)
        );
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Blocked("x".into()), false),
            (true, None)
        );
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Unsaved, false),
            (true, None)
        );
        assert_eq!(
            screen_sync(&edited, &saved, &Apply::Unsaved, true),
            (true, None)
        );
        assert_eq!(
            screen_sync(
                &saved,
                &saved,
                &Apply::Applied { hour: 1, minute: 2 },
                false
            ),
            (false, None)
        );
        assert_eq!(
            screen_sync(&saved, &saved, &Apply::Failed, false),
            (false, None)
        );
    }

    #[test]
    fn battery_levels() {
        assert_eq!(
            [
                None,
                Some(80),
                Some(21),
                Some(20),
                Some(11),
                Some(10),
                Some(0)
            ]
            .map(battery_level),
            [0, 0, 0, 1, 1, 2, 2]
        );
    }

    fn si<'a>() -> SendIn<'a> {
        SendIn {
            has_media: true,
            is_gif: false,
            stand: true,
            busy: false,
            erasing: false,
            progress: 0,
            remaining_ms: None,
            result: "",
            result_error: false,
            confirm: "",
            slot: 1,
            slot_filled: true,
        }
    }

    #[test]
    fn duration_text_units_and_rounding() {
        assert_eq!(duration_text(0), "yaklaşık 1 saniye");
        assert_eq!(duration_text(45_000), "yaklaşık 45 saniye");
        assert_eq!(duration_text(59_000), "yaklaşık 59 saniye");
        assert_eq!(duration_text(59_600), "yaklaşık 60 saniye");
        assert_eq!(duration_text(60_000), "yaklaşık 1 dakika");
        assert_eq!(duration_text(90_000), "yaklaşık 1,5 dakika");
        assert_eq!(duration_text(120_000), "yaklaşık 2 dakika");
        // 218,5 sn = 3,64 dk → en yakın yarım dakika 3,5.
        assert_eq!(duration_text(218_500), "yaklaşık 3,5 dakika");
        // 437 sn = 7,28 dk → 7,5.
        assert_eq!(duration_text(437_000), "yaklaşık 7,5 dakika");
        // Yeni tempo: 190 tam ekran kare 387,463 sn; 95 kare 193,731 sn.
        assert_eq!(duration_text(387_463), "yaklaşık 6,5 dakika");
        assert_eq!(duration_text(193_731), "yaklaşık 3 dakika");
        assert_eq!(duration_text(449_000), "yaklaşık 7,5 dakika");
        assert_eq!(duration_text(466_000), "yaklaşık 8 dakika");
    }

    #[test]
    fn remaining_time_uses_percentage_and_threshold() {
        assert_eq!(remaining_ms(10_000, 0), None);
        assert_eq!(remaining_ms(10_000, 2), None);
        assert_eq!(remaining_ms(10_000, 3), Some(323_333));
        assert_eq!(remaining_ms(10_000, 50), Some(10_000));
        assert_eq!(remaining_ms(10_000, 100), None);
    }

    #[test]
    fn screen_steps_rules() {
        let s = screen_steps(true, false, false, true, false);
        assert_eq!(
            (s.step1, s.step2_enabled, s.send_enabled),
            (1, false, false)
        );
        let p = screen_steps(true, true, false, true, false);
        assert_eq!(
            (p.step1, p.step2_enabled, p.send_enabled),
            (2, true, true)
        );
        let g = screen_steps(true, true, true, true, false);
        assert_eq!((g.step2_enabled, g.send_enabled), (false, true));
        assert!(!screen_steps(true, true, false, false, false).send_enabled);
        assert!(!screen_steps(true, true, false, true, true).send_enabled);
        let busy = screen_steps(true, true, false, true, true);
        assert!(!busy.step2_enabled, "gönderim sürerken adım 2 kilitli");
        assert!(!screen_steps(false, true, false, true, false).send_enabled);
    }

    #[test]
    fn send_line_priorities() {
        let b = SendIn {
            busy: true,
            progress: 42,
            ..si()
        };
        assert_eq!(send_line(&b), ("Yükleniyor… %42".into(), 4));
        let with_rem = SendIn {
            busy: true,
            progress: 23,
            remaining_ms: Some(180_000),
            ..si()
        };
        assert_eq!(
            send_line(&with_rem),
            ("Yükleniyor… %23 · yaklaşık 3 dakika kaldı".into(), 4)
        );
        let er = SendIn {
            busy: true,
            erasing: true,
            progress: 60,
            ..si()
        };
        assert_eq!(send_line(&er), ("Siliniyor… %60".into(), 4));
        let c = SendIn {
            confirm: "Bugün 50 yazma oldu.",
            ..si()
        };
        assert_eq!(send_line(&c).1, 0);
        let ok = SendIn {
            result: "✓ Gönderildi. Standın tuşuyla resim ekranına geçin.",
            ..si()
        };
        assert_eq!(send_line(&ok).1, 2);
        let err = SendIn {
            result: "Gönderilemedi: zaman aşımı",
            result_error: true,
            ..si()
        };
        assert_eq!(send_line(&err).1, 3);
        assert_eq!(
            send_line(&SendIn {
                stand: false,
                ..si()
            })
            .0,
            "Stand bağlı değil; bağlanınca gönderebilirsiniz."
        );
        assert_eq!(
            send_line(&SendIn {
                has_media: false,
                ..si()
            })
            .0,
            "Önce bir resim seçin."
        );
        assert_eq!(
            send_line(&SendIn {
                is_gif: true,
                ..si()
            })
            .0,
            "GIF'in tek bir ekranı var; öncekinin yerine geçer."
        );
        assert_eq!(
            send_line(&si()).0,
            "⚠ Yuva 2'deki resmin üzerine yazılır. Stand belleği sınırlı yazıma dayanır; sık göndermeyin."
        );
        assert_eq!(
            send_line(&SendIn {
                slot: 2,
                slot_filled: false,
                ..si()
            })
            .0,
            "Yuva 3 için yerel önizleme yok (cihazdaki içerik bilinmiyor). Stand belleği sınırlı yazıma dayanır; sık göndermeyin."
        );

        let mut rf = st(true, false, Some(70), Some(true));
        rf.read_failed = true;
        let cv_rf = conn_view(&Ok(rf));
        assert_eq!(cv_rf.title, "Okuma hatası");
        assert_eq!(cv_rf.overview_sub, "Bağlı, ancak fare ayarları okunamadı.");
    }

    #[test]
    fn overview_profiles_keeps_active_visible() {
        let n: Vec<String> = ["A", "B", "C", "D", "E", "F", "G"]
            .map(String::from)
            .to_vec();
        assert_eq!(overview_profiles(&n, "B", 5), vec![0, 1, 2, 3, 4]);
        assert_eq!(overview_profiles(&n, "G", 5), vec![0, 1, 2, 3, 6]);
        assert_eq!(overview_profiles(&n, "Yok", 5), vec![0, 1, 2, 3, 4]);
        assert_eq!(overview_profiles(&n[..2], "", 5), vec![0, 1]);
    }

    #[test]
    fn locative_and_file_info() {
        assert_eq!(
            [1, 2, 3, 4, 5].map(slot_locative),
            ["'deki", "'deki", "'teki", "'teki", "'teki"]
        );
        assert_eq!(file_info(1920, 1080, false), "1920×1080 · ortadan kırpıldı");
        assert_eq!(file_info(64, 64, true), "64×64 · tamamı sığdırıldı");
    }

    #[test]
    fn dpi_slider_piecewise() {
        assert_eq!(
            [0, 250, 500, 750, 1000].map(slider_to_dpi),
            [50, 1600, 3200, 22600, 42000]
        );
        assert_eq!([50, 3200, 42000].map(dpi_to_slider), [0, 500, 1000]);
        for d in (50..=3200).step_by(50) {
            assert_eq!(slider_to_dpi(dpi_to_slider(d)), d);
        }
        for d in (3250..=42000).step_by(50) {
            assert!(slider_to_dpi(dpi_to_slider(d)).abs_diff(d) <= 50);
        }
        for p in 0..1000 {
            assert!(slider_to_dpi(p) <= slider_to_dpi(p + 1));
        }
    }

    #[test]
    fn dpi_slider_clamps_and_rounds() {
        assert_eq!((dpi_to_slider(0), dpi_to_slider(60000)), (0, 1000));
        assert_eq!((slider_to_dpi(-5), slider_to_dpi(2000)), (50, 42000));
        let p = dpi_to_slider(1234);
        assert!((0..=500).contains(&p));
        assert_eq!(slider_to_dpi(p) % 50, 0);
    }

    #[test]
    fn profile_strip_rules() {
        assert_eq!(
            profile_strip("Ofis", "CS2").as_deref(),
            Some("Yalnız 'Ofis' profiline kaydedilir.")
        );
        assert_eq!(profile_strip("Ofis", "Ofis"), None);
        assert_eq!(profile_strip("Ofis", ""), None);
        assert_eq!(profile_strip("", "CS2"), None);
    }

    #[test]
    fn default_hint_names_profile() {
        assert_eq!(default_hint("Ofis"), "Şu an varsayılan profil: Ofis");
        assert_eq!(default_hint(""), "Şu an varsayılan profil: —");
    }

    #[test]
    fn align_positions() {
        assert_eq!(align_pos(Align::TopLeft, 30, 12), (4, 4));
        assert_eq!(align_pos(Align::TopRight, 30, 12), (94, 4));
        assert_eq!(align_pos(Align::BottomLeft, 30, 12), (4, 112));
        assert_eq!(align_pos(Align::BottomRight, 30, 12), (94, 112));
        assert_eq!(align_pos(Align::Center, 30, 12), (49, 58));
    }
}
