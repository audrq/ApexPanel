//! Slint'siz görünüm mantığı: bağlantı kutusu, üst bant, durum satırı ve Genel bakış türetmeleri.

use super::client::ClientError;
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
    const ABSENT_SUB: &str = "Fare bulunamadı. Alıcının takılı olduğundan emin olun.";
    match r {
        Err(ClientError::NoServer) => ConnView {
            connected: false,
            stand: false,
            title: "Bağlı değil".into(),
            detail: "Arka plan hizmeti çalışmıyor".into(),
            link: "—".into(),
            battery: None,
            overview_sub: "Arka plan hizmeti çalışmıyor. Uygulama sayfasından başlatın.".into(),
        },
        Err(e) => ConnView {
            connected: false,
            stand: false,
            title: "Bağlı değil".into(),
            detail: e.to_string(),
            link: "—".into(),
            battery: None,
            overview_sub: ABSENT_SUB.into(),
        },
        Ok(st) if st.driver_conflict => ConnView {
            connected: false,
            stand: false,
            title: "Yazma durduruldu".into(),
            detail: "Orijinal Ajazz programı açık".into(),
            link: "—".into(),
            battery: None,
            overview_sub: "Orijinal Ajazz programı açık; yazma durduruldu.".into(),
        },
        Ok(st) if !st.connected => ConnView {
            connected: false,
            stand: false,
            title: "Bağlı değil".into(),
            detail: "Fareyi ya da alıcıyı takın".into(),
            link: "—".into(),
            battery: None,
            overview_sub: ABSENT_SUB.into(),
        },
        Ok(st) => {
            let title = if st.mouse_awake {
                "Bağlı"
            } else {
                "Fare uyuyor"
            };
            let detail = match st.battery {
                Some(b) => format!("AJ159 APEX · Pil %{b}"),
                None => "AJ159 APEX".into(),
            };
            let link = match st.via_receiver {
                Some(true) => "Kablosuz · 2.4G",
                Some(false) => "Kablolu",
                None => "—",
            };
            let overview_sub = if st.mouse_awake {
                "AJ159 APEX bağlı ve hazır."
            } else {
                "AJ159 APEX uyuyor; hareket ettirince uyanır."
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
        return Some((
            format!("Kaydedildi. {}", warnings.join(" · ")),
            false,
            false,
        ));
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
    match apply {
        Apply::Pending => StatusView {
            text: "Uygulanıyor…".into(),
            kind: 0,
            actions: false,
            save: false,
        },
        Apply::Unsaved => StatusView {
            text: "Kaydedilmemiş ekran değişikliği · Standa gönderince kaydedilir".into(),
            kind: 0,
            actions: true,
            save: true,
        },
        Apply::Failed if detail_above => StatusView {
            text: "⚠ Uygulanamadı — ayrıntı üstte".into(),
            kind: 2,
            actions: true,
            save: false,
        },
        Apply::Failed => StatusView {
            text: "⚠ Uygulanamadı".into(),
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
            text: format!("✓ Uygulandı · {hour:02}:{minute:02}"),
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
            text: "Bağlı değil · değişiklikler kaydedilir, fare bağlanınca uygulanır".into(),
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
        let ok = status_view(&Apply::Applied { hour: 14, minute: 2 }, true, false);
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
            (f_closed.text.as_str(), f_closed.kind, f_closed.actions, f_closed.save),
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
        assert_eq!(status_view(&Apply::Pending, false, false).text, "Uygulanıyor…");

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
            screen_sync(&saved, &saved, &Apply::Applied { hour: 1, minute: 2 }, false),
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
            [None, Some(80), Some(21), Some(20), Some(11), Some(10), Some(0)].map(battery_level),
            [0, 0, 0, 1, 1, 2, 2]
        );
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
}
