//! Hub ile aygıt işçisi arasındaki iletiler.

use crate::config::Profile;
use crate::ipc::{PipeRequest, PipeResponse};
use apex_screen::{Fit, GifQuality};
use std::sync::mpsc;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Hub penceresine "kuyrukta olay var" haberi.
pub const WM_APP_EVENT: u32 = WM_APP + 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceStatus {
    pub connected: bool,
    pub mouse_awake: bool,
    pub read_failed: bool,
    pub dpi_stages: Vec<u32>,
    pub active_stage: u8,
    /// Bağlantı alıcı üzerinden: stand ekranı var.
    pub screen: bool,
}

/// İşçiye verilen ekran yüklemesi.
pub enum ScreenJob {
    /// Çizilmiş 128×128 RGB görüntü, katman 0..=4.
    Layer { layer: u8, rgb: Vec<u8> },
    /// GIF dosyasını işçi okur.
    Gif {
        path: String,
        fit: Fit,
        quality: GifQuality,
        zoom: u16,
        offset_x: i16,
        offset_y: i16,
    },
    /// Ekran belleğinin tümünü sil (~55 sn).
    Erase,
}

pub enum ScreenEvent {
    Progress(u8),
    /// Yükleme bitti; `preview` gönderilen görüntü (GIF'te ilk kare).
    Done {
        result: Result<(), String>,
        preview: Option<Vec<u8>>,
    },
    /// Kendiliğinden yapılan saat eşitlemesi başarısız.
    ClockFailed(String),
}

pub enum AppEvent {
    Device(DeviceStatus),
    Battery(Option<u8>),
    DpiStage(u8),
    ProfileApplied(String),
    DriverConflict(bool),
    /// Çakışma yalnızca açık kalmış `iot_driver` sürecinden mi (orijinal arayüz kapalı)?
    DriverLeftover(bool),
    /// İlk yazmadan önce alınan yedeğin yolu; hub config'e kaydeder.
    BackupSaved(String),
    /// İlk çalıştırmada farenin o anki ayarları; hub varsayılan profil olarak kaydeder
    /// (adı hub koyar).
    FirstProfile(Profile),
    Error(String),
    Screen(ScreenEvent),
    Pipe(PipeRequest, mpsc::Sender<PipeResponse>),
}

pub enum DeviceCmd {
    /// Profili `slot` yuvasına uygula (varsayılan profil 0, öteki hepsi 1).
    ApplyProfile {
        profile: Profile,
        slot: u8,
    },
    /// Farenin ayarlarını okur; cevap (profil JSON'u ya da hata) doğrudan boru iş parçacığına gider.
    ReadSettings(mpsc::Sender<PipeResponse>),
    /// Etkin yuvanın tuş matrisinin ilk 6 girişini okur; cevap doğrudan boru iş parçacığına gider.
    ReadKeys(mpsc::Sender<PipeResponse>),
    /// Yedeği geri yükler; cevap doğrudan boru iş parçacığına gider.
    RestoreBackup(mpsc::Sender<PipeResponse>),
    /// Ekran yüklemesi; işçiyi bitene dek meşgul eder, sonuç `AppEvent::Screen` ile döner.
    Screen(ScreenJob),
    /// Standın saatini sistem saatinden ayarlar; kanal varsa cevap oraya gider.
    ClockSync(Option<mpsc::Sender<PipeResponse>>),
    /// Yerel profil oluşturulduğunda/içe aktarıldığında bekleyen ilk profil okumasını iptal eder.
    CancelFirstProfile,
    Rescan,
    /// İşçi tutamaçları bırakıp bitince verilen kanala haber yollar (bkz. `device::shutdown`).
    Shutdown(mpsc::Sender<()>),
}

/// İşçi ve dinleyici iş parçacıklarının hub'a olay göndermesi için kopyalanabilir uç.
#[derive(Clone)]
pub struct EventSink {
    tx: mpsc::Sender<AppEvent>,
    hwnd: isize,
}

impl EventSink {
    pub fn new(tx: mpsc::Sender<AppEvent>, hwnd: isize) -> Self {
        Self { tx, hwnd }
    }

    /// Olayı kuyruğa koyar ve hub penceresini uyandırır. Hub kapandıysa sessizce vazgeçer.
    pub fn send(&self, ev: AppEvent) {
        if self.tx.send(ev).is_ok() {
            // SAFETY: PostMessageW herhangi bir iş parçacığından çağrılabilir; pencere
            // kapanmışsa çağrı yalnızca başarısız olur.
            unsafe {
                PostMessageW(self.hwnd as HWND, WM_APP_EVENT, 0, 0);
            }
        }
    }
}
