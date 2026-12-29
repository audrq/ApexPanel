//! Boru protokolünün mesaj türleri (Faz 3 ayar penceresi bu biçime yazar). Her ileti tek
//! satır UTF-8 JSON + `\n`; alan adları `config.toml` gibi kebab-case, komutlar snake_case.

use crate::config::Config;
use apex_screen::{Fit, GifQuality};
use serde::{Deserialize, Serialize};

/// Boru adı; tek örnek, sırayla bir istemci.
pub const PIPE_NAME: &str = r"\\.\pipe\ApexPanel";

fn gif_zoom_default() -> u16 {
    100
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PipeRequest {
    Status,
    GetConfig,
    SetConfig {
        config: Box<Config>,
    },
    ApplyProfile {
        name: String,
    },
    Pin {
        name: Option<String>,
    },
    ReadMouse,
    ReadKeys,
    RestoreBackup,
    /// Kayıtlı tasarımı katmana (0..=4) gönderir. `force_same`: değişmemiş içerik de
    /// yazılsın; `wear_ok`: günlük 50+ yazma onaylandı.
    ScreenSend {
        design: String,
        layer: u8,
        #[serde(default)]
        force_same: bool,
        #[serde(default)]
        wear_ok: bool,
    },
    ScreenSendGif {
        path: String,
        #[serde(default)]
        fit: Fit,
        /// Kare seçimi (akıcılık); eski istemci göndermezse tüm kareler.
        #[serde(default)]
        quality: GifQuality,
        /// Yakınlaştırma yüzdesi (100..=800; hub kırpar).
        #[serde(default = "gif_zoom_default")]
        zoom: u16,
        #[serde(default)]
        offset_x: i16,
        #[serde(default)]
        offset_y: i16,
        #[serde(default)]
        force_same: bool,
        #[serde(default)]
        wear_ok: bool,
    },
    /// Standdaki tüm resim ve GIF'leri siler.
    ScreenErase,
    ScreenStatus,
    ClockSync,
    /// Açık kalmış `iot_driver` sürecini kapatır (yalnızca orijinal arayüz kapalıyken).
    KillHelper,
}

/// `screen_status` cevabı.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ScreenStatus {
    pub busy: bool,
    /// Yükleme yüzdesi.
    pub progress: u8,
    /// Süren iş ekran silme.
    #[serde(default)]
    pub erasing: bool,
    pub error: Option<String>,
    /// Otomatik panonun çizim uyarısı (hata değil).
    #[serde(default)]
    pub warning: Option<String>,
    /// Bugünkü elle + otomatik yazma.
    pub writes_today: u32,
    /// Bugünkü otomatik yazma.
    pub auto_today: u32,
    /// Otomatik yazmanın günlük sınırı.
    pub daily_cap: u32,
    pub writes_total: u32,
    /// Otomatik güncelleme açıkken sonraki yazmaya en erken kalan saniye.
    pub next_auto_s: Option<u64>,
    /// Katman başına son gönderilen PNG yolu.
    pub layers: Vec<Option<String>>,
    pub gif: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PipeResponse {
    pub ok: bool,
    pub data: Option<serde_json::Value>,
    pub error: Option<String>,
}

impl PipeResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn ok_empty() -> Self {
        Self {
            ok: true,
            data: None,
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(msg.into()),
        }
    }

    /// Veri taşıyan sonucu cevaba çevirir.
    pub fn from_data<T: Serialize>(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => match serde_json::to_value(v) {
                Ok(v) => Self::ok(v),
                Err(e) => Self::err(e.to_string()),
            },
            Err(e) => Self::err(e),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct StatusData {
    pub connected: bool,
    pub mouse_awake: bool,
    pub battery: Option<u8>,
    pub active_profile: String,
    pub pinned: Option<String>,
    pub driver_conflict: bool,
    pub dpi_stages: Vec<u32>,
    pub active_stage: u8,
    pub config_broken: bool,
    /// Son aygıt/yazma hatası; bir profil başarıyla uygulanınca temizlenir.
    #[serde(default)]
    pub last_error: Option<String>,
    /// Çakışma yalnızca açık kalmış `iot_driver` sürecinden.
    #[serde(default)]
    pub driver_leftover: bool,
    /// Alıcı/stand üzerinden bağlı; eski hub'da `None`.
    #[serde(default)]
    pub via_receiver: Option<bool>,
    /// Son yoklamada fare cevabı okunamadı/çözülemedi (`Asleep` değil, protokol/veri hatası).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_failed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_json_shapes() {
        let r: PipeRequest =
            serde_json::from_str(r#"{"cmd":"apply_profile","name":"CS2"}"#).unwrap();
        assert_eq!(r, PipeRequest::ApplyProfile { name: "CS2".into() });
        assert_eq!(
            serde_json::to_string(&PipeRequest::ApplyProfile { name: "CS2".into() }).unwrap(),
            r#"{"cmd":"apply_profile","name":"CS2"}"#
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"status"}"#).unwrap(),
            PipeRequest::Status
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"pin","name":null}"#).unwrap(),
            PipeRequest::Pin { name: None }
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"read_mouse"}"#).unwrap(),
            PipeRequest::ReadMouse
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"read_keys"}"#).unwrap(),
            PipeRequest::ReadKeys
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"restore_backup"}"#).unwrap(),
            PipeRequest::RestoreBackup
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(
                r#"{"cmd":"screen_send","design":"Pano","layer":2}"#
            )
            .unwrap(),
            PipeRequest::ScreenSend {
                design: "Pano".into(),
                layer: 2,
                force_same: false,
                wear_ok: false
            }
        );
        assert_eq!(
            serde_json::to_string(&PipeRequest::ScreenSendGif {
                path: "a.gif".into(),
                fit: Fit::Cover,
                quality: GifQuality::Balanced,
                zoom: 150,
                offset_x: -12,
                offset_y: 8,
                force_same: true,
                wear_ok: false
            })
            .unwrap(),
            r#"{"cmd":"screen_send_gif","path":"a.gif","fit":"cover","quality":"balanced","zoom":150,"offset_x":-12,"offset_y":8,"force_same":true,"wear_ok":false}"#
        );
        // Yeni alanları olmayan eski istemci isteği varsayılanlarla çözülür.
        assert_eq!(
            serde_json::from_str::<PipeRequest>(
                r#"{"cmd":"screen_send_gif","path":"a.gif","fit":"cover"}"#
            )
            .unwrap(),
            PipeRequest::ScreenSendGif {
                path: "a.gif".into(),
                fit: Fit::Cover,
                quality: GifQuality::Full,
                zoom: 100,
                offset_x: 0,
                offset_y: 0,
                force_same: false,
                wear_ok: false
            }
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"screen_status"}"#).unwrap(),
            PipeRequest::ScreenStatus
        );
        assert_eq!(
            serde_json::from_str::<PipeRequest>(r#"{"cmd":"clock_sync"}"#).unwrap(),
            PipeRequest::ClockSync
        );
        let set = serde_json::to_string(&PipeRequest::SetConfig {
            config: Box::default(),
        })
        .unwrap();
        assert!(
            set.starts_with(r#"{"cmd":"set_config","config":{"#),
            "{set}"
        );
        assert!(matches!(
            serde_json::from_str::<PipeRequest>(&set).unwrap(),
            PipeRequest::SetConfig { .. }
        ));
        assert!(serde_json::from_str::<PipeRequest>(r#"{"cmd":"yok"}"#).is_err());
    }

    #[test]
    fn status_last_error_is_backward_compatible() {
        let old = r#"{"connected":true,"mouse_awake":true,"battery":null,"active_profile":"A","pinned":null,"driver_conflict":false,"dpi_stages":[],"active_stage":0,"config_broken":false}"#;
        let st: StatusData = serde_json::from_str(old).unwrap();
        assert_eq!(st.last_error, None);
        assert!(!st.driver_leftover);
    }

    #[test]
    fn status_without_via_receiver_is_compatible() {
        let old = r#"{"connected":true,"mouse_awake":true,"battery":null,"active_profile":"A","pinned":null,"driver_conflict":false,"dpi_stages":[],"active_stage":0,"config_broken":false}"#;
        assert_eq!(
            serde_json::from_str::<StatusData>(old)
                .unwrap()
                .via_receiver,
            None
        );
    }

    #[test]
    fn response_json_shape() {
        let s = serde_json::to_string(&PipeResponse::err("x")).unwrap();
        assert_eq!(s, r#"{"ok":false,"data":null,"error":"x"}"#);
    }
}
