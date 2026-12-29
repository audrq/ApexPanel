//! Arka plan hub'ı: gizli pencere, ileti döngüsü ve tüm durum (`Hub`).
//!
//! Aygıt G/Ç'si hub'da yapılmaz; işçi `EventSink` ile olay yollar, hub `DeviceCmd` gönderir.
//! Pencere prosedürü duruma `GWLP_USERDATA` ile ulaşır. Aygıt ya da menü gibi bloklayan
//! çağrılar sırasında ödünç tutulmaz; durum `RefCell` içindedir ve yeniden girişte
//! `try_borrow_mut` başarısızsa ileti ertelenir. Gönderilen (sent) iletilerden `TaskbarCreated`
//! ve `WM_DEVICECHANGE` duruma hiç dokunmaz.

use crate::autostart;
use crate::config::{Config, LoadOutcome};
use crate::device;
use crate::device::screen::UploadError;
use crate::events::{
    AppEvent, DeviceCmd, DeviceStatus, EventSink, ScreenEvent, ScreenJob, WM_APP_EVENT,
};
use crate::icon::battery_icon;
use crate::ipc::{PipeRequest, PipeResponse, StatusData, PIPE_NAME};
use crate::logic::battery::BatteryAlerter;
use crate::logic::profile_select::select;
use crate::logic::screen_policy::ClockCtl;
use crate::pipe;
use crate::screen_store::{self, Now, Outcome, ScreenCtl};
use crate::{foreground, osd, tray};
use apex_hid::guard::{self, KillError};
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, IsWindow, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterDeviceNotificationW, RegisterWindowMessageW, SetTimer, SetWindowLongPtrW,
    TranslateMessage, UnregisterDeviceNotification, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE,
    DBT_DEVTYP_DEVICEINTERFACE, DEVICE_NOTIFY_WINDOW_HANDLE, DEV_BROADCAST_DEVICEINTERFACE_W,
    GWLP_USERDATA, HICON, MSG, WM_APP, WM_CLOSE, WM_DESTROY, WM_DEVICECHANGE, WM_LBUTTONUP,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

const ID_RESCAN: usize = 2;
const ID_TRAY_RETRY: usize = 3;
/// Otomatik pano ve saat eşitleme turu.
const ID_SCREEN: usize = 4;
/// "Çıkış" sonrası ayar penceresinin kapanmasını bekleme turu.
const ID_EXIT_WAIT: usize = 5;
const EXIT_TICK_MS: u32 = 100;
/// Pencere kapandıktan sonraki kaydın (`FLUSH_WAIT`) ve `--ui` bekçisinin önce temiz
/// bitmesinin (`SHUTDOWN_WAIT + 2 sn`) ardından çıkış sonlandırılır ya da iptal edilir.
const EXIT_WAIT: std::time::Duration =
    crate::ui::SHUTDOWN_WAIT.saturating_add(std::time::Duration::from_secs(2));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExitStep {
    Wait,
    Cancel,
    KillChild,
    Quit,
}

/// Çıkış turu kararı: süre içinde ayar penceresi/süreci açıksa beklenir; süre dolunca
/// pencere görünür ve yanıt veriyorsa (ör. dosya seçici açık) çıkış iptal edilir,
/// pencere gizli ya da yanıtsızsa çocuk süreç sonlandırılıp (çocuk değilse öldürülmeden)
/// hub çıkar.
fn exit_step(
    now: std::time::Instant,
    deadline: std::time::Instant,
    child_alive: bool,
    ui_running: bool,
    window: crate::winfront::WindowState,
) -> ExitStep {
    let open = child_alive || ui_running || window != crate::winfront::WindowState::None;
    if !open {
        return ExitStep::Quit;
    }
    if now < deadline {
        return ExitStep::Wait;
    }
    if window == crate::winfront::WindowState::Visible {
        return ExitStep::Cancel;
    }
    if child_alive {
        ExitStep::KillChild
    } else {
        ExitStep::Quit
    }
}

const SCREEN_TICK_MS: u32 = 10_000;
/// Aygıt değişikliği ileti sağanağını tek `Rescan`'a indirger.
const RESCAN_DELAY_MS: u32 = 300;
const TRAY_RETRY_MS: u32 = 2000;
const TRAY_RETRY_MAX: u32 = 30;
/// Boru iş parçacığının hub/işçi cevabını bekleme süresi.
const PIPE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Aygıt işi gerektiren istekler (fare ve tuş matrisi okuma) için.
const PIPE_TIMEOUT_DEVICE: std::time::Duration = std::time::Duration::from_secs(30);
/// Yedek geri yükleme: 3 yuvaya kadar ayar + tuş kaydı olan her yuvada 6'şar tuş (her ack'siz SET
/// ~1,1 sn) ve geri alma payı 60 sn'yi aşabilir; süre dolsa da işçi yazmayı sürdürür.
const PIPE_TIMEOUT_RESTORE: std::time::Duration = std::time::Duration::from_secs(120);

/// Arayüzden gelen config'te hub'ın yönettiği alanları (yedek yolu, kablolu yazma) mevcut
/// değerinde tutar; ayrıca arayüz henüz profil yokken açılıp yalnızca yerel ayar kaydettiyse
/// bu sırada arka planın içe aktardığı `FirstProfile` silinmez.
fn keep_hub_owned(new: &mut Config, cur: &Config) {
    new.backup_path = cur.backup_path.clone();
    new.wired_write = cur.wired_write;
    if new.profiles.is_empty() && !cur.profiles.is_empty() {
        new.profiles = cur.profiles.clone();
        if new.profile(&cur.default_profile).is_some() {
            new.default_profile = cur.default_profile.clone();
        }
        if new.pinned_profile.is_none() {
            new.pinned_profile = cur.pinned_profile.clone();
        }
    }
}

/// Kayıt defteri güncellemesi başarısız olursa `new.autostart` eski değerine geri alınır ki
/// `config.toml`, tepsi menüsü ve ayarlar penceresi gerçek `Run` kaydıyla tutarlı kalsın.
fn sync_autostart_with_rollback(
    backend: &mut dyn autostart::RunBackend,
    old_autostart: bool,
    new_cfg: &mut Config,
    exe: &std::path::Path,
) -> Option<String> {
    if new_cfg.autostart == old_autostart || exe.as_os_str().is_empty() {
        return None;
    }
    match autostart::set_with(backend, new_cfg.autostart, exe) {
        Ok(()) => None,
        Err(e) => {
            new_cfg.autostart = old_autostart;
            Some(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Could not update Windows startup: {e}"),
                crate::i18n::Locale::ZhCn => format!("无法更新开机启动项：{e}"),
                crate::i18n::Locale::Tr => format!("Açılışta başlatma ayarlanamadı: {e}"),
            })
        }
    }
}

/// `SetConfig` sonrasında fare profilinin yeniden değerlendirilip değerlendirilmeyeceğini belirler:
/// `(active_profile_sifirlansin_mi, evaluate_foreground_calissin_mi)`.
/// Yalnızca yerel ayarlar (ekran, pil/OSD, açılış, dil, geçiş gecikmesi) değiştiyse fareye
/// gereksiz `ApplyProfile` gönderilmez.
fn should_reevaluate_mouse(
    old: &Config,
    new: &Config,
    active: Option<&str>,
    fg_exe: Option<&str>,
) -> (bool, bool) {
    if new.profiles.is_empty() {
        return (active.is_some(), false);
    }
    let profiles_changed = old.profiles != new.profiles;
    let routing_changed = old.default_profile != new.default_profile
        || old.pinned_profile != new.pinned_profile
        || old.games != new.games;
    if !profiles_changed && !routing_changed {
        return (false, false);
    }
    let next_target = select(new, fg_exe);
    if new.profile(next_target).is_none() {
        let active_gone = active.is_some_and(|a| new.profile(a).is_none());
        return (active_gone, false);
    }
    let active_unchanged =
        active.is_some_and(|a| new.profile(a).is_some() && old.profile(a) == new.profile(a));
    let target_unchanged = old.profile(next_target) == new.profile(next_target);
    if !routing_changed && active_unchanged && target_unchanged {
        return (false, false);
    }
    let slot_changed =
        (old.default_profile == next_target) != (new.default_profile == next_target);
    let reset_active = if active == Some(next_target) && active_unchanged && !slot_changed {
        false
    } else {
        match active {
            Some(a) => {
                (a != next_target && (!target_unchanged || routing_changed))
                    || !active_unchanged
                    || slot_changed
            }
            None => profiles_changed || routing_changed,
        }
    };
    (reset_active, true)
}

/// Boru isteği süre içinde cevaplanmadığında dönen ileti.
fn timeout_message(req: &PipeRequest) -> &'static str {
    match req {
        PipeRequest::RestoreBackup => crate::i18n::pick(
            "timeout: restore may still be running on the device, please wait",
            "超时：设备端恢复操作可能仍在进行中，请稍候",
            "zaman aşımı: geri yükleme cihazda sürüyor olabilir, bitmesini bekleyin",
        ),
        _ => crate::i18n::pick("timeout", "请求超时", "zaman aşımı"),
    }
}

fn pipe_timeout(req: &PipeRequest) -> std::time::Duration {
    match req {
        PipeRequest::RestoreBackup => PIPE_TIMEOUT_RESTORE,
        PipeRequest::ReadMouse
        | PipeRequest::ReadKeys
        | PipeRequest::ClockSync
        | PipeRequest::ScreenSend { .. }
        | PipeRequest::ScreenSendGif { .. }
        | PipeRequest::ScreenErase => PIPE_TIMEOUT_DEVICE,
        _ => PIPE_TIMEOUT,
    }
}
/// TaskbarCreated geldi: simgeyi yeniden ekle (duruma yalnızca ileti döngüsünde dokunulur).
const WM_APP_READD: u32 = WM_APP + 3;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// Menü açıkken ikinci menü açılmasın.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// HID arayüz sınıfı GUID'i `{4D1E55B2-F16F-11CF-88CB-001111000030}`.
const HID_CLASS: GUID = GUID {
    data1: 0x4D1E_55B2,
    data2: 0xF16F,
    data3: 0x11CF,
    data4: [0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

/// Yerel saatten dosya adı damgası `YYYYMMDD-HHMMSS`.
fn stamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME düz veridir; GetLocalTime onu doldurur.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

use crate::wide;

/// Pil, ayarlı en yüksek uyarı eşiğinin altına indi mi (simge kırmızı olur).
fn is_warn(pct: Option<u8>, thresholds: &[u8]) -> bool {
    match (pct, thresholds.iter().max()) {
        (Some(p), Some(&t)) => p <= t,
        _ => false,
    }
}

/// Son hata: hata olayı saklanır, profil başarıyla uygulanınca temizlenir.
fn track_error(cur: &mut Option<String>, ev: &AppEvent) {
    match ev {
        AppEvent::Error(m) if m.is_empty() => *cur = None,
        AppEvent::Error(m) => *cur = Some(m.clone()),
        AppEvent::ProfileApplied(_) => *cur = None,
        _ => {}
    }
}

/// Orijinal sürücü arka plan sürecini kapatma hatasının kullanıcı metni (hub ve sihirbaz ortak).
pub(crate) fn kill_error_text(err: KillError) -> &'static str {
    match err {
        KillError::UiRunning => crate::i18n::pick(
            "The official Ajazz app is running; close it first.",
            "黑爵官方驱动界面正在运行，请先将其关闭。",
            "Orijinal Ajazz programı çalışıyor; önce onu kapatın.",
        ),
        KillError::Failed => crate::i18n::pick(
            "Could not close process. End iot_driver in Task Manager.",
            "无法结束进程，请在任务管理器中手动结束 iot_driver。",
            "Süreç kapatılamadı. Görev Yöneticisi'nden iot_driver sürecini sonlandırın.",
        ),
    }
}

struct Hub {
    hwnd: HWND,
    cfg: Config,
    cfg_path: PathBuf,
    exe: PathBuf,
    /// Ayar dosyası bozuk: asla kaydetme.
    config_broken: bool,
    rx: Receiver<AppEvent>,
    device_tx: Option<Sender<DeviceCmd>>,
    alerter: BatteryAlerter,
    /// İşçiden henüz durum gelmediyse None.
    device: Option<DeviceStatus>,
    battery: Option<u8>,
    driver_conflict: bool,
    /// Çakışma yalnızca açık kalmış `iot_driver` sürecinden.
    driver_leftover: bool,
    /// "Çıkış" seçildi: ayar penceresinin kapanması en geç bu ana dek beklenir.
    exit_deadline: Option<std::time::Instant>,
    /// Son seçilen (uygulanması istenen) profil.
    active_profile: Option<String>,
    icon: HICON,
    icon_key: (Option<u8>, bool),
    tray_ok: bool,
    tray_retries: u32,
    /// Simge eklenince gösterilecek açılış bildirimi.
    pending_notice: Option<(String, String)>,
    /// Son aygıt/yazma hatası (boru durumunda gösterilir).
    last_error: Option<String>,
    /// Başlatılmış ayar penceresi süreci.
    settings_child: Option<std::process::Child>,
    screen: ScreenCtl,
    clock: ClockCtl,
}

impl Hub {
    fn warn(&self) -> bool {
        is_warn(self.battery, &self.cfg.battery.thresholds)
    }

    fn profile_label(&self) -> String {
        match &self.active_profile {
            Some(p) => p.clone(),
            None => self.cfg.default_profile.clone(),
        }
    }

    fn tip(&self) -> String {
        let connected = self.device.as_ref().map(|d| d.connected).unwrap_or(true);
        let raw_names: Vec<String> = self.cfg.profiles.iter().map(|p| p.name.clone()).collect();
        let raw_label = self.profile_label();
        let shown_label = crate::i18n::display_profile_name(&raw_label, &raw_names);
        tray::tooltip(
            self.driver_conflict,
            self.driver_leftover,
            connected,
            self.battery,
            shown_label,
            self.config_broken,
        )
    }

    /// Güncel pil/uyarı durumuna göre simgeyi yeniler; tepsiye bağlı olabilecek eski simgeyi
    /// (çağıran tepsiyi güncelledikten sonra bırakması için) döndürür, değişmediyse null.
    fn swap_icon(&mut self) -> HICON {
        let key = (self.battery, self.warn());
        if key == self.icon_key {
            return null_mut();
        }
        let new = battery_icon(key.0, key.1);
        if new.is_null() {
            return null_mut();
        }
        self.icon_key = key;
        std::mem::replace(&mut self.icon, new)
    }

    fn try_add_tray(&mut self) {
        if self.tray_ok {
            return;
        }
        // Tepsi henüz yokken gelen pil olayları da simgeye yansısın.
        let old = self.swap_icon();
        if !old.is_null() {
            // SAFETY: eski simge tepsiye hiç eklenmemişti ya da kaldırıldı; başka yerde tutulmuyor.
            unsafe {
                DestroyIcon(old);
            }
        }
        if tray::add(self.hwnd, self.icon, &self.tip()) {
            self.tray_ok = true;
            // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
            unsafe {
                KillTimer(self.hwnd, ID_TRAY_RETRY);
            }
            if let Some((t, m)) = self.pending_notice.take() {
                tray::notify(self.hwnd, &t, &m);
            }
        } else if self.tray_retries < TRAY_RETRY_MAX {
            // Açılışta Explorer henüz hazır olmayabilir.
            self.tray_retries += 1;
            // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
            unsafe {
                SetTimer(self.hwnd, ID_TRAY_RETRY, TRAY_RETRY_MS, None);
            }
        } else {
            // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
            unsafe {
                KillTimer(self.hwnd, ID_TRAY_RETRY);
            }
        }
    }

    /// Simge ve ipucunu duruma göre günceller.
    fn refresh_tray(&mut self) {
        if !self.tray_ok {
            return;
        }
        let old = self.swap_icon();
        tray::modify(self.hwnd, self.icon, &self.tip());
        if !old.is_null() {
            // SAFETY: eski simge artık tepsiye bağlı değil ve başka yerde tutulmuyor.
            unsafe {
                DestroyIcon(old);
            }
        }
    }

    fn save_config(&mut self) {
        if self.config_broken {
            return;
        }
        if let Err(e) = self.cfg.save(&self.cfg_path) {
            tray::notify(
                self.hwnd,
                crate::i18n::pick("Could not save settings", "无法保存设置", "Ayarlar kaydedilemedi"),
                &e.to_string(),
            );
        }
    }

    /// Öne gelen pencereye göre profili seçer; etkinden farklıysa işçiye iletir.
    fn evaluate_foreground(&mut self) {
        let exe = foreground::foreground_exe();
        let name = select(&self.cfg, exe.as_deref()).to_string();
        if self.active_profile.as_deref() == Some(name.as_str()) {
            return;
        }
        self.apply_profile(name);
    }

    /// Profili işçiye iletir ve etkin profil yapar (yuva hesabı dahil).
    fn apply_profile(&mut self, name: String) {
        // Varsayılan profil cihazın 0. yuvasında, öteki hepsi 1. yuvada durur.
        let slot = u8::from(name != self.cfg.default_profile);
        let usable = self.cfg.profile(&name).filter(|p| p.has_usable_dpi());
        if let (Some(tx), Some(p)) = (&self.device_tx, usable) {
            let cmd = DeviceCmd::ApplyProfile {
                profile: p.clone(),
                slot,
            };
            if tx.send(cmd).is_err() {
                self.device_tx = None;
            }
        }
        self.active_profile = Some(name);
        self.refresh_tray();
    }

    fn send_cmd(&mut self, cmd: DeviceCmd) {
        if let Some(tx) = &self.device_tx {
            if tx.send(cmd).is_err() {
                self.device_tx = None;
            }
        }
    }

    /// Stand ekranına şu an yazılabilir mi (değilse nedeni).
    fn screen_ready(&self) -> Result<(), String> {
        if self.device_tx.is_none() {
            return Err(crate::i18n::pick(
                "Device worker is not running",
                "设备后台线程未运行",
                "Aygıt işçisi çalışmıyor",
            )
            .into());
        }
        if self.driver_conflict {
            return Err(UploadError::DriverRunning.to_string());
        }
        match &self.device {
            Some(d) if d.screen => Ok(()),
            Some(d) if d.connected => Err(UploadError::NotDongle.to_string()),
            _ => Err(crate::i18n::pick(
                "Dock is not connected",
                "底座未连接",
                "Stand bağlı değil",
            )
            .into()),
        }
    }

    fn send_job(&mut self, job: ScreenJob) {
        self.send_cmd(DeviceCmd::Screen(job));
        if self.device_tx.is_none() {
            self.screen.finish(
                Err(crate::i18n::pick(
                    "Device worker is not running",
                    "设备后台线程未运行",
                    "Aygıt işçisi çalışmıyor",
                )
                .into()),
                None,
            );
        }
    }

    /// Elle gönderim sonucunu boru cevabına çevirir ve yüklemeyi başlatır.
    fn dispatch(&mut self, r: Result<Outcome, String>) -> PipeResponse {
        match r {
            Ok(Outcome::Upload(job, warnings)) => {
                self.send_job(job);
                if warnings.is_empty() {
                    PipeResponse::ok_empty()
                } else {
                    PipeResponse::ok(serde_json::json!({ "warnings": warnings }))
                }
            }
            Ok(Outcome::Unchanged) => PipeResponse::ok(serde_json::json!({ "unchanged": true })),
            Err(e) => PipeResponse::err(e),
        }
    }

    /// Bağlanma ve sistem saati atlamasında, yoksa günde bir eşitleme.
    fn clock_tick(&mut self) {
        let mono = std::time::Instant::now();
        self.clock.watch(mono, screen_store::local_now().1);
        if self.cfg.screen.clock_sync
            && !self.screen.busy()
            && self.screen_ready().is_ok()
            && self.clock.take_due(mono)
        {
            self.send_cmd(DeviceCmd::ClockSync(None));
        }
    }

    fn screen_tick(&mut self) {
        self.clock_tick();
        if self.screen_ready().is_err() {
            return;
        }
        let profile = self.profile_label();
        if let Some(job) = self
            .screen
            .auto_tick(&self.cfg.screen, &profile, Now::read())
        {
            self.send_job(job);
        }
    }

    fn on_event(&mut self, ev: AppEvent) {
        track_error(&mut self.last_error, &ev);
        match ev {
            AppEvent::Device(st) => {
                if !st.connected {
                    self.battery = None;
                }
                if st.mouse_awake
                    && !st.read_failed
                    && self.device.as_ref().is_some_and(|prev| prev.read_failed)
                {
                    self.last_error = None;
                }
                if let Some(&dpi) = st
                    .dpi_stages
                    .get(usize::from(st.active_stage))
                    .filter(|&&v| v != 0 && st.mouse_awake)
                {
                    self.screen.note_dpi(dpi, std::time::Instant::now());
                }
                let connected_now = st.screen && !self.device.as_ref().is_some_and(|d| d.screen);
                self.device = Some(st);
                if connected_now {
                    self.clock.request();
                    self.clock_tick();
                }
                self.refresh_tray();
            }
            AppEvent::Battery(pct) => {
                self.battery = pct;
                self.screen.note_battery(pct);
                if let (Some(p), true) = (pct, self.cfg.battery.notify) {
                    if self.alerter.update(p).is_some() {
                        let (title, body) = match crate::i18n::locale() {
                            crate::i18n::Locale::En => (
                                "Mouse battery low",
                                format!("Battery is at {p}%. Please charge the mouse."),
                            ),
                            crate::i18n::Locale::ZhCn => (
                                "鼠标电量不足",
                                format!("当前电量 {p}%，请及时为鼠标充电。"),
                            ),
                            crate::i18n::Locale::Tr => (
                                "Fare pili azaldı",
                                format!("Pil %{p}. Fareyi şarja takın."),
                            ),
                        };
                        tray::notify(self.hwnd, title, &body);
                    }
                }
                self.refresh_tray();
            }
            AppEvent::DpiStage(i) => {
                let stage_info = self.device.as_mut().and_then(|d| {
                    let dpi = *d.dpi_stages.get(usize::from(i)).filter(|&&v| v != 0)?;
                    d.active_stage = i;
                    Some((dpi, d.dpi_stages.clone()))
                });
                if let Some((dpi, stages)) = stage_info {
                    self.screen.note_dpi(dpi, std::time::Instant::now());
                    osd::show_stages(&format!("{dpi} DPI"), &stages, i, &self.cfg.osd);
                }
            }
            AppEvent::ProfileApplied(name) => {
                let raw_names: Vec<String> =
                    self.cfg.profiles.iter().map(|p| p.name.clone()).collect();
                let shown = crate::i18n::display_profile_name(&name, &raw_names);
                let line = self.cfg.profile(&name).and_then(|p| {
                    p.dpi_stages
                        .get(usize::from(p.active_stage))
                        .copied()
                        .filter(|&v| v != 0)
                        .map(|dpi| (dpi, p.dpi_stages.as_slice(), p.active_stage))
                });
                match line {
                    Some((dpi, stages, active)) => osd::show_stages(
                        &format!("{shown}\n{dpi} DPI"),
                        stages,
                        active,
                        &self.cfg.osd,
                    ),
                    None => osd::show(shown, None, &self.cfg.osd),
                }
                self.active_profile = Some(name);
                self.refresh_tray();
            }
            AppEvent::DriverConflict(c) => {
                self.driver_conflict = c;
                self.refresh_tray();
            }
            AppEvent::DriverLeftover(l) => {
                self.driver_leftover = l;
                self.refresh_tray();
                if l {
                    tray::notify(
                        self.hwnd,
                        "ApexPanel",
                        crate::i18n::pick(
                            "The official driver's background process (iot_driver) is still running; you can close it from Settings.",
                            "黑爵官方后台进程（iot_driver）仍在运行，可在设置窗口中一键结束。",
                            "Orijinal yazılımın arka plan süreci (iot_driver) açık kalmış; Ayarlar penceresinden kapatabilirsiniz.",
                        ),
                    );
                }
            }
            AppEvent::BackupSaved(path) => {
                self.cfg.backup_path = Some(path);
                self.save_config();
            }
            AppEvent::FirstProfile(mut p) => {
                if self.cfg.profiles.is_empty() {
                    let trimmed = self.cfg.default_profile.trim();
                    let name = if !crate::config::is_valid_saved_profile_name(trimmed)
                        || crate::i18n::is_builtin_default_name(trimmed)
                    {
                        crate::i18n::default_profile_name().to_string()
                    } else {
                        trimmed.to_string()
                    };
                    p.name = name.clone();
                    self.cfg.default_profile = name.clone();
                    self.cfg.profiles.insert(0, p);
                    self.active_profile = Some(name);
                    self.save_config();
                    self.refresh_tray();
                }
            }
            AppEvent::Error(msg) => {
                if !msg.is_empty() {
                    tray::notify(self.hwnd, "ApexPanel", &msg);
                }
            }
            AppEvent::Screen(ev) => match ev {
                ScreenEvent::Progress(p) => self.screen.progress(p),
                ScreenEvent::Done { result, preview } => self.screen.finish(result, preview),
                ScreenEvent::ClockFailed(m) => self.screen.fail(m),
            },
            AppEvent::Pipe(req, reply) => self.on_pipe(req, reply),
        }
    }

    fn status_data(&self) -> StatusData {
        let d = self.device.clone().unwrap_or_default();
        StatusData {
            connected: d.connected && !self.driver_conflict,
            mouse_awake: d.mouse_awake,
            battery: self.battery,
            active_profile: self.profile_label(),
            pinned: self.cfg.pinned_profile.clone(),
            driver_conflict: self.driver_conflict,
            driver_leftover: self.driver_conflict && self.driver_leftover,
            dpi_stages: d.dpi_stages,
            active_stage: d.active_stage,
            config_broken: self.config_broken,
            last_error: self.last_error.clone(),
            via_receiver: self.device.as_ref().map(|d| d.screen),
            read_failed: d.read_failed,
        }
    }

    /// Boru isteğini karşılar. Aygıt G/Ç'si gerektirenler cevap kanalıyla işçiye devredilir
    /// (hub beklemez); gerisi hemen cevaplanır.
    fn on_pipe(&mut self, req: PipeRequest, reply: Sender<PipeResponse>) {
        let resp = match req {
            PipeRequest::Status => PipeResponse::from_data(Ok(self.status_data())),
            PipeRequest::GetConfig => PipeResponse::from_data(Ok(&self.cfg)),
            PipeRequest::SetConfig { config } => self.set_config(*config),
            PipeRequest::ApplyProfile { name } => {
                if self.cfg.profile(&name).is_none() {
                    PipeResponse::err(match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Profile not found: {name}"),
                        crate::i18n::Locale::ZhCn => format!("未找到配置：{name}"),
                        crate::i18n::Locale::Tr => format!("Profil bulunamadı: {name}"),
                    })
                } else if self
                    .cfg
                    .profile(&name)
                    .is_some_and(|p| !p.has_usable_dpi())
                {
                    PipeResponse::err(match crate::i18n::locale() {
                        crate::i18n::Locale::En => {
                            format!("Cannot apply profile '{name}': DPI list is empty")
                        }
                        crate::i18n::Locale::ZhCn => {
                            format!("无法应用配置“{name}”：无启用的 DPI 档位")
                        }
                        crate::i18n::Locale::Tr => {
                            format!("Profil '{name}' uygulanamaz: DPI listesi boş")
                        }
                    })
                } else {
                    self.apply_profile(name);
                    PipeResponse::ok_empty()
                }
            }
            PipeRequest::Pin { name } => match name {
                Some(n) if self.cfg.profile(&n).is_none() => {
                    PipeResponse::err(match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Profile not found: {n}"),
                        crate::i18n::Locale::ZhCn => format!("未找到配置：{n}"),
                        crate::i18n::Locale::Tr => format!("Profil bulunamadı: {n}"),
                    })
                }
                name => {
                    self.cfg.pinned_profile = name;
                    self.save_config();
                    self.evaluate_foreground();
                    PipeResponse::ok_empty()
                }
            },
            PipeRequest::KillHelper => match guard::terminate_helpers() {
                Ok(()) => {
                    // İşçi sürücü denetimini beklemeden yineler ve yeniden bağlanır.
                    self.send_cmd(DeviceCmd::Rescan);
                    PipeResponse::ok_empty()
                }
                Err(e) => PipeResponse::err(kill_error_text(e)),
            },
            PipeRequest::ScreenStatus => {
                PipeResponse::from_data(Ok(self.screen.status(&self.cfg.screen, Now::read())))
            }
            PipeRequest::ScreenSend {
                design,
                layer,
                force_same,
                wear_ok,
            } => {
                let profile = self.profile_label();
                let r = self.screen_ready().and_then(|()| {
                    self.screen.send_design(
                        &self.cfg.screen,
                        &design,
                        layer,
                        force_same,
                        wear_ok,
                        &profile,
                        Now::read(),
                    )
                });
                self.dispatch(r)
            }
            PipeRequest::ScreenSendGif {
                path,
                fit,
                quality,
                zoom,
                offset_x,
                offset_y,
                force_same,
                wear_ok,
            } => {
                let r = self.screen_ready().and_then(|()| {
                    self.screen.send_gif(
                        &path,
                        fit,
                        quality,
                        zoom,
                        offset_x,
                        offset_y,
                        force_same,
                        wear_ok,
                        Now::read(),
                    )
                });
                self.dispatch(r)
            }
            PipeRequest::ScreenErase => {
                let r = self
                    .screen_ready()
                    .and_then(|()| self.screen.start_erase(Now::read()));
                self.dispatch(r)
            }
            PipeRequest::ClockSync => {
                let worker_dead = || {
                    crate::i18n::pick(
                        "Device worker is not running",
                        "设备后台线程未运行",
                        "Aygıt işçisi çalışmıyor",
                    )
                };
                let r = self.screen_ready().and_then(|()| {
                    if self.screen.busy() {
                        return Err(crate::i18n::pick(
                            "Upload in progress",
                            "正在上传中",
                            "Yükleme sürüyor",
                        )
                        .into());
                    }
                    self.clock.manual(std::time::Instant::now()).map_err(|s| {
                        match crate::i18n::locale() {
                            crate::i18n::Locale::En => {
                                format!("Clock was just synced; wait {s} s")
                            }
                            crate::i18n::Locale::ZhCn => {
                                format!("刚刚同步过时间，请等待 {s} 秒")
                            }
                            crate::i18n::Locale::Tr => {
                                format!("Saat az önce eşitlendi; {s} sn bekleyin")
                            }
                        }
                    })
                });
                match r {
                    Err(e) => PipeResponse::err(e),
                    Ok(()) => {
                        self.send_cmd(DeviceCmd::ClockSync(Some(reply.clone())));
                        if self.device_tx.is_some() {
                            return;
                        }
                        PipeResponse::err(worker_dead())
                    }
                }
            }
            PipeRequest::ReadMouse | PipeRequest::ReadKeys | PipeRequest::RestoreBackup => {
                let cmd = match req {
                    PipeRequest::ReadMouse => DeviceCmd::ReadSettings(reply.clone()),
                    PipeRequest::ReadKeys => DeviceCmd::ReadKeys(reply.clone()),
                    _ => DeviceCmd::RestoreBackup(reply.clone()),
                };
                match &self.device_tx {
                    Some(tx) if tx.send(cmd).is_ok() => return,
                    _ => {
                        self.device_tx = None;
                        PipeResponse::err(crate::i18n::pick(
                            "Device worker is not running",
                            "设备后台线程未运行",
                            "Aygıt işçisi çalışmıyor",
                        ))
                    }
                }
            }
        };
        let _ = reply.send(resp);
    }

    /// Arayüzden gelen ayarı doğrular, kaydeder (bozuk dosya bilerek ezilir), açılışta başlatmayı
    /// eşitler ve etkin ayarları yeniden uygular.
    fn set_config(&mut self, mut new: Config) -> PipeResponse {
        let mut warnings = new.sanitize();
        // Yedek yolunu hub yönetir; arayüzden gelen değer yok sayılır.
        keep_hub_owned(&mut new, &self.cfg);
        if self.config_broken && self.cfg_path.exists() {
            let bad = self
                .cfg_path
                .with_file_name(format!("config.toml.bad-{}", stamp()));
            if let Err(e) = std::fs::copy(&self.cfg_path, &bad) {
                return PipeResponse::err(match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not back up broken config file: {e}"),
                    crate::i18n::Locale::ZhCn => format!("无法备份损坏的配置文件：{e}"),
                    crate::i18n::Locale::Tr => format!("Bozuk ayar dosyası kopyalanamadı: {e}"),
                });
            }
            warnings.push(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Broken file saved as {}", bad.display()),
                crate::i18n::Locale::ZhCn => format!("已将损坏的文件备份为 {}", bad.display()),
                crate::i18n::Locale::Tr => format!("Bozuk dosya {} olarak saklandı", bad.display()),
            });
        }
        warnings.extend(screen_store::import_images(
            &self.cfg_path.with_file_name("screen"),
            &mut new.screen.designs,
        ));
        if let Some(w) = sync_autostart_with_rollback(
            &mut autostart::Win32RunBackend,
            self.cfg.autostart,
            &mut new,
            &self.exe,
        ) {
            warnings.push(w);
        }
        if let Err(e) = new.save(&self.cfg_path) {
            // Disk kaydı da başarısızsa kayıt defterini eski durumuna döndür.
            if new.autostart != self.cfg.autostart && !self.exe.as_os_str().is_empty() {
                let _ = autostart::set(self.cfg.autostart, &self.exe);
            }
            return PipeResponse::err(match crate::i18n::locale() {
                crate::i18n::Locale::En => format!("Could not save settings: {e}"),
                crate::i18n::Locale::ZhCn => format!("无法保存设置：{e}"),
                crate::i18n::Locale::Tr => format!("Ayarlar kaydedilemedi: {e}"),
            });
        }
        foreground::set_delay(new.switch_delay_ms);
        self.alerter = BatteryAlerter::new(&new.battery.thresholds);
        if new.language != self.cfg.language {
            crate::i18n::set_global_locale(new.language.resolve());
        }
        let (reset_active, eval_mouse) = should_reevaluate_mouse(
            &self.cfg,
            &new,
            self.active_profile.as_deref(),
            foreground::foreground_exe().as_deref(),
        );
        let cancel_first = self.cfg.profiles.is_empty() && !new.profiles.is_empty();
        self.cfg = new;
        self.config_broken = false;
        if cancel_first {
            self.send_cmd(DeviceCmd::CancelFirstProfile);
        }
        if reset_active {
            self.active_profile = None;
        }
        if eval_mouse {
            self.evaluate_foreground();
        }
        self.refresh_tray();
        PipeResponse::ok(serde_json::json!({ "config": &self.cfg, "warnings": warnings }))
    }

    /// Ayar penceresini (`--ui`, ayrı süreç) açar; zaten çalışıyorsa ikincisini başlatmaz.
    fn open_settings(&mut self) {
        if self.exe.as_os_str().is_empty() || self.exit_deadline.is_some() {
            return;
        }
        if let Some(c) = self.settings_child.as_mut() {
            if matches!(c.try_wait(), Ok(None)) {
                // Zaten açık: pencereyi (simgedeyse eski hâline getirip) öne al.
                crate::winfront::bring_to_front(crate::ui::PENCERE_BASLIGI, Some(c.id()));
                return;
            }
            self.settings_child = None;
        }
        match std::process::Command::new(&self.exe).arg("--ui").spawn() {
            Ok(c) => self.settings_child = Some(c),
            Err(e) => {
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not open settings window: {e}"),
                    crate::i18n::Locale::ZhCn => format!("无法打开设置窗口：{e}"),
                    crate::i18n::Locale::Tr => format!("Ayar penceresi açılamadı: {e}"),
                };
                tray::notify(self.hwnd, "ApexPanel", &msg);
            }
        }
    }

    fn toggle_tray_autostart(
        &mut self,
        backend: &mut dyn autostart::RunBackend,
    ) -> Result<bool, (&'static str, String)> {
        let startup_title = crate::i18n::pick(
            "Could not update startup",
            "无法更新开机启动",
            "Açılışta başlatma ayarlanamadı",
        );
        if self.exe.as_os_str().is_empty() {
            return Err((
                startup_title,
                crate::i18n::pick(
                    "Executable path could not be determined.",
                    "未找到当前程序路径。",
                    "Uygulama yolu bulunamadı.",
                )
                .into(),
            ));
        }
        if self.config_broken {
            return Err((
                startup_title,
                crate::i18n::pick(
                    "Settings file is corrupted; cannot update startup.",
                    "配置文件已损坏，无法更新开机启动。",
                    "Ayar dosyası bozuk; açılışta başlatma değiştirilemedi.",
                )
                .into(),
            ));
        }
        let prev = self.cfg.autostart;
        let want = !prev;
        if let Err(e) = autostart::set_with(backend, want, &self.exe) {
            return Err((startup_title, e.to_string()));
        }
        self.cfg.autostart = want;
        if let Err(e) = self.cfg.save(&self.cfg_path) {
            self.cfg.autostart = prev;
            let _ = autostart::set_with(backend, prev, &self.exe);
            return Err((
                crate::i18n::pick(
                    "Could not save settings",
                    "无法保存设置",
                    "Ayarlar kaydedilemedi",
                ),
                e.to_string(),
            ));
        }
        Ok(want)
    }

    fn on_menu(&mut self, choice: tray::MenuChoice, names: &[String]) {
        match choice {
            tray::MenuChoice::Settings => self.open_settings(),
            tray::MenuChoice::Profile(i) => {
                // Menü açıkken ayarlar değişmiş olabilir: seçim, menünün ad listesinden çözülür.
                let name = names.get(i).filter(|n| self.cfg.profile(n).is_some());
                if let Some(name) = name {
                    self.cfg.pinned_profile = Some(name.clone());
                    self.save_config();
                    self.evaluate_foreground();
                }
            }
            tray::MenuChoice::Auto => {
                self.cfg.pinned_profile = None;
                self.save_config();
                self.evaluate_foreground();
            }
            tray::MenuChoice::Autostart => {
                if let Err((title, body)) = self.toggle_tray_autostart(&mut autostart::Win32RunBackend)
                {
                    if !self.hwnd.is_null() {
                        tray::notify(self.hwnd, title, &body);
                    }
                }
            }
            tray::MenuChoice::Exit => {
                // Döngü hemen bırakılmaz: kapanan pencere bekleyen ayarını boruya yollayabilsin.
                crate::winfront::close_windows(crate::ui::PENCERE_BASLIGI);
                self.exit_deadline = Some(std::time::Instant::now() + EXIT_WAIT);
                // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                unsafe {
                    SetTimer(self.hwnd, ID_EXIT_WAIT, EXIT_TICK_MS, None);
                }
            }
        }
    }

    /// Ayar penceresi kapandıysa döngüden çıkar; süre dolduysa görünür pencerede çıkışı iptal
    /// edip pencereyi öne getirir, gizli/yanıtsız çocuk süreci sonlandırıp çıkar.
    fn exit_tick(&mut self) {
        let Some(deadline) = self.exit_deadline else {
            return;
        };
        let child_pid = self
            .settings_child
            .as_mut()
            .and_then(|c| matches!(c.try_wait(), Ok(None)).then(|| c.id()));
        let child_alive = child_pid.is_some();
        let window = crate::winfront::window_state(crate::ui::PENCERE_BASLIGI, child_pid);
        match exit_step(
            std::time::Instant::now(),
            deadline,
            child_alive,
            crate::ui::running(),
            window,
        ) {
            ExitStep::Wait => {}
            ExitStep::Cancel => {
                self.exit_deadline = None;
                // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                unsafe {
                    KillTimer(self.hwnd, ID_EXIT_WAIT);
                }
                crate::winfront::bring_to_front(crate::ui::PENCERE_BASLIGI, child_pid);
            }
            ExitStep::KillChild => {
                self.exit_deadline = None;
                // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                unsafe {
                    KillTimer(self.hwnd, ID_EXIT_WAIT);
                }
                if let Some(c) = self.settings_child.as_mut().filter(|_| child_alive) {
                    let _ = c.kill();
                }
                // SAFETY: yalnızca ileti döngüsüne WM_QUIT kuyruklar.
                unsafe {
                    PostQuitMessage(0);
                }
            }
            ExitStep::Quit => {
                self.exit_deadline = None;
                // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                unsafe {
                    KillTimer(self.hwnd, ID_EXIT_WAIT);
                }
                // SAFETY: yalnızca ileti döngüsüne WM_QUIT kuyruklar.
                unsafe {
                    PostQuitMessage(0);
                }
            }
        }
    }
}

/// Pencereye bağlı durumu ödünç alıp `f`'i çalıştırır. Ödünç alınamazsa (yeniden giriş) ya da
/// durum henüz/artık yoksa `None`; `f` içinde bloklayan menü çağrısı yapılmaz.
fn with_hub<R>(hwnd: HWND, f: impl FnOnce(&mut Hub) -> R) -> Option<R> {
    // SAFETY: GWLP_USERDATA ya sıfır ya da `run` içinde `Box::into_raw` ile verilen, döngü
    // bitene dek yaşayan bir `RefCell<Hub>`'ı gösterir; yalnızca paylaşılan başvuru alınır.
    let cell = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Hub>).as_ref()? };
    let mut guard = cell.try_borrow_mut().ok()?;
    Some(f(&mut guard))
}

fn show_menu(hwnd: HWND) {
    if MENU_OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    let snap = with_hub(hwnd, |h| {
        let raw_names: Vec<String> = h.cfg.profiles.iter().map(|p| p.name.clone()).collect();
        let display_names: Vec<String> = raw_names
            .iter()
            .map(|n| crate::i18n::display_profile_name(n, &raw_names).to_string())
            .collect();
        (raw_names, display_names, h.cfg.pinned_profile.clone(), h.cfg.autostart)
    });
    if let Some((raw_names, display_names, pinned, autostart)) = snap {
        let pinned_idx = pinned
            .as_deref()
            .and_then(|p| raw_names.iter().position(|n| n == p));
        let pinned_display = pinned_idx.and_then(|i| display_names.get(i).map(String::as_str));
        // Ödünç bırakıldı; menü (bloklayıcı) sırasında olaylar işlenebilir.
        if let Some(c) = tray::show_menu(hwnd, &display_names, pinned_display, autostart) {
            with_hub(hwnd, |h| h.on_menu(c, &raw_names));
        }
    }
    MENU_OPEN.store(false, Ordering::Relaxed);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let tb = TASKBAR_CREATED.load(Ordering::Relaxed);
    if tb != 0 && msg == tb {
        // Gönderilen ileti olabilir: duruma dokunma, döngüye bırak.
        // SAFETY: PostMessageW her zaman güvenlidir.
        unsafe {
            PostMessageW(hwnd, WM_APP_READD, 0, 0);
        }
        return 0;
    }
    match msg {
        WM_APP_EVENT => {
            let done = with_hub(hwnd, |h| {
                while let Ok(ev) = h.rx.try_recv() {
                    h.on_event(ev);
                }
            });
            if done.is_none() && has_state(hwnd) {
                // Yeniden giriş: olaylar kaybolmasın, sonra tekrar dene.
                // SAFETY: PostMessageW her zaman güvenlidir.
                unsafe {
                    PostMessageW(hwnd, WM_APP_EVENT, 0, 0);
                }
            }
            0
        }
        WM_APP_READD => {
            let done = with_hub(hwnd, |h| {
                h.tray_ok = false;
                h.tray_retries = 0;
                h.try_add_tray();
            });
            if done.is_none() && has_state(hwnd) {
                // SAFETY: PostMessageW her zaman güvenlidir.
                unsafe {
                    PostMessageW(hwnd, WM_APP_READD, 0, 0);
                }
            }
            0
        }
        tray::WM_TRAY => {
            match (lp & 0xFFFF) as u32 {
                WM_RBUTTONUP => show_menu(hwnd),
                WM_LBUTTONUP => {
                    with_hub(hwnd, |h| h.open_settings());
                }
                _ => {}
            }
            0
        }
        // Zamanlayıcılar ödünç alınamazsa kurulu kalır ve yeniden tetiklenir.
        WM_TIMER => {
            match wp {
                ID_EXIT_WAIT => {
                    with_hub(hwnd, Hub::exit_tick);
                }
                foreground::ID_SWITCH => {
                    with_hub(hwnd, |h| {
                        // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                        unsafe {
                            KillTimer(hwnd, foreground::ID_SWITCH);
                        }
                        h.evaluate_foreground();
                    });
                }
                ID_RESCAN => {
                    with_hub(hwnd, |h| {
                        // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                        unsafe {
                            KillTimer(hwnd, ID_RESCAN);
                        }
                        h.send_cmd(DeviceCmd::Rescan);
                    });
                }
                ID_TRAY_RETRY => {
                    with_hub(hwnd, |h| {
                        // try_add_tray gerekirse yeniden kurar.
                        // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                        unsafe {
                            KillTimer(hwnd, ID_TRAY_RETRY);
                        }
                        h.try_add_tray();
                    });
                }
                ID_SCREEN => {
                    with_hub(hwnd, |h| h.screen_tick());
                }
                _ => {}
            }
            0
        }
        WM_DEVICECHANGE => {
            let w = wp as u32;
            if w == DBT_DEVICEARRIVAL || w == DBT_DEVICEREMOVECOMPLETE {
                // Duruma dokunmadan yalnızca (sıfırlanan) zamanlayıcıyı kurar.
                // SAFETY: zamanlayıcı bu pencerenin kendisinindir.
                unsafe {
                    SetTimer(hwnd, ID_RESCAN, RESCAN_DELAY_MS, None);
                }
            }
            1
        }
        // Dışarıdan kapatma: döngüden çık, temizlik `run` sonunda aynı yoldan yapılır.
        WM_CLOSE | WM_DESTROY => {
            // SAFETY: yalnızca ileti döngüsüne WM_QUIT kuyruklar.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: iletiyi olduğu gibi varsayılan işleyiciye aktarır.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn has_state(hwnd: HWND) -> bool {
    // SAFETY: yalnızca pencere verisini okur.
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 }
}

/// Hub'ı kurar ve ileti döngüsünü çalıştırır; "Çıkış" seçilince döner.
/// `start_worker`, pencere hazır olunca aygıt işçisini başlatıp komut kanalını verir
/// (işçi henüz yoksa `None` döner).
pub fn run(
    cfg: Config,
    cfg_path: PathBuf,
    outcome: LoadOutcome,
    exe: PathBuf,
    open_ui_on_ready: bool,
    start_worker: impl FnOnce(EventSink) -> Option<Sender<DeviceCmd>>,
) {
    let class = wide("ApexPanelHub");
    // SAFETY: sınıf adı sıfır sonlandırmalı ve çağrı süresince yaşar. Pencere gösterilmez;
    // ileti-yalnız pencere olmaz çünkü yayın iletileri (TaskbarCreated, aygıt) gerekir.
    let hwnd = unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Relaxed,
        );
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    crate::i18n::set_global_locale(cfg.language.resolve());
    let (tx, rx) = mpsc::channel();
    let (config_broken, mut pending_notice) = match &outcome {
        LoadOutcome::Missing => (false, None),
        LoadOutcome::Broken(_) => (
            true,
            Some((
                crate::i18n::pick("Settings file corrupted", "配置文件已损坏", "Ayar dosyası bozuk")
                    .to_string(),
                crate::i18n::pick(
                    "Using default settings; your file was not overwritten.",
                    "已使用默认设置运行，原文件未被覆盖。",
                    "Varsayılan ayarlar kullanılıyor; dosya değiştirilmedi.",
                )
                .to_string(),
            )),
        ),
        LoadOutcome::Loaded(w) if w.is_empty() => (false, None),
        LoadOutcome::Loaded(w) => {
            let mut text = w[0].clone();
            if w.len() > 1 {
                let more = w.len() - 1;
                match crate::i18n::locale() {
                    crate::i18n::Locale::En => text.push_str(&format!(" (+{more} more fixes)")),
                    crate::i18n::Locale::ZhCn => text.push_str(&format!("（另有 {more} 项自动修正）")),
                    crate::i18n::Locale::Tr => text.push_str(&format!(" (+{more} düzeltme daha)")),
                }
            }
            (
                false,
                Some((
                    crate::i18n::pick(
                        "Settings file sanitized",
                        "配置文件已自动修正",
                        "Ayar dosyası düzeltildi",
                    )
                    .to_string(),
                    text,
                )),
            )
        }
    };

    let sink = EventSink::new(tx, hwnd as isize);
    let pipe_sink = sink.clone();
    let mut pipe_server = match pipe::spawn(PIPE_NAME, move |req| {
        let (rtx, rrx) = mpsc::channel();
        let limit = pipe_timeout(&req);
        let late = timeout_message(&req);
        pipe_sink.send(AppEvent::Pipe(req, rtx));
        rrx.recv_timeout(limit)
            .unwrap_or_else(|_| PipeResponse::err(late))
    }) {
        Ok(s) => Some(s),
        Err(e) => {
            // Ad meşgulse (başka bir örnek) program çalışmaya devam eder; yalnızca arayüz bağlanamaz.
            pending_notice = pending_notice.or(Some((
                "Arayüz borusu açılamadı".to_string(),
                format!("Ayar penceresi bağlanamayabilir: {e}"),
            )));
            None
        }
    };

    let screen = ScreenCtl::new(cfg_path.with_file_name("screen"), Now::read());
    let mut state = Hub {
        screen,
        clock: ClockCtl::default(),
        hwnd,
        alerter: BatteryAlerter::new(&cfg.battery.thresholds),
        cfg,
        cfg_path,
        exe,
        config_broken,
        rx,
        device_tx: None,
        device: None,
        battery: None,
        driver_conflict: false,
        driver_leftover: false,
        exit_deadline: None,
        active_profile: None,
        icon: battery_icon(None, false),
        icon_key: (None, false),
        tray_ok: false,
        tray_retries: 0,
        pending_notice,
        last_error: None,
        settings_child: None,
    };
    let delay = state.cfg.switch_delay_ms;

    // Başlangıç çağrıları pencereye durum bağlanmadan önce yapılır: bu sırada (Shell_NotifyIconW
    // vb.) gelebilecek gönderilmiş iletiler duruma ulaşamaz.
    state.device_tx = start_worker(sink);
    state.try_add_tray();
    state.evaluate_foreground();
    if open_ui_on_ready && pipe_server.is_some() {
        state.open_settings();
    }

    let raw = Box::into_raw(Box::new(RefCell::new(state)));
    // SAFETY: raw geçerli bir RefCell<Hub>'dır; döngü bitip USERDATA sıfırlanana dek serbest
    // bırakılmaz.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        SetTimer(hwnd, ID_SCREEN, SCREEN_TICK_MS, None);
    }

    let hook = foreground::install(hwnd, delay);
    let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
        dbcc_size: std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
        dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE,
        dbcc_reserved: 0,
        dbcc_classguid: HID_CLASS,
        dbcc_name: [0],
    };
    // SAFETY: filter çağrı süresince yaşar; pencere tutamacı geçerlidir.
    let notif = unsafe {
        RegisterDeviceNotificationW(
            hwnd,
            &filter as *const _ as *const core::ffi::c_void,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        )
    };

    // SAFETY: MSG yerel ve sıfırlanmıştır; standart ileti döngüsü. Çıkış "Çıkış" menüsünden ya da
    // dışarıdan WM_CLOSE/WM_DESTROY ile gelen WM_QUIT'tir.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Temizlik: kanca ve bildirimi bırak, işçiyi durdur, simgeyi kaldır.
    foreground::uninstall(hook);
    if !notif.is_null() {
        // SAFETY: notif Register çağrısından döndü ve bir kez bırakılır.
        unsafe {
            UnregisterDeviceNotification(notif);
        }
    }
    // SAFETY: USERDATA, durum geri alınmadan önce sıfırlanır; wndproc artık duruma ulaşamaz.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    // SAFETY: döngü bitti; raw tek sahibidir ve burada geri alınır.
    let h = unsafe { Box::from_raw(raw) }.into_inner();
    if h.tray_ok {
        tray::delete(hwnd);
    }
    // SAFETY: simge hub'a aittir ve tepsiden kaldırıldı.
    unsafe {
        DestroyIcon(h.icon);
    }
    // İşçi sürmekte olan yazmayı bitirip tutamaçları bırakana dek (en çok 5 sn) beklenir; aksi
    // halde süreç SET'ler arasında ölüp fareyi yarım ayarla bırakabilir.
    if let Some(tx) = &h.device_tx {
        device::shutdown(tx, std::time::Duration::from_secs(5));
    }
    // Olay alıcısı düşünce bekleyen boru istekleri hemen hata alır; sonra sunucu durdurulur.
    drop(h);
    if let Some(s) = pipe_server.as_mut() {
        s.stop();
    }
    osd::destroy();
    // SAFETY: pencere dışarıdan zaten yok edilmiş olabilir (WM_CLOSE/WM_DESTROY).
    unsafe {
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn restore_backup_pipe_timeout_is_120s_with_ongoing_message() {
        use super::*;
        assert_eq!(
            pipe_timeout(&PipeRequest::RestoreBackup),
            std::time::Duration::from_secs(120)
        );
        assert!(timeout_message(&PipeRequest::RestoreBackup)
            .contains("cihazda sürüyor olabilir, bitmesini bekleyin"));
        assert_eq!(timeout_message(&PipeRequest::Status), "zaman aşımı");
        let send = PipeRequest::ScreenSend {
            design: "Pano".into(),
            layer: 0,
            force_same: false,
            wear_ok: false,
        };
        let gif = PipeRequest::ScreenSendGif {
            path: "a.gif".into(),
            fit: Default::default(),
            quality: Default::default(),
            zoom: 100,
            offset_x: 0,
            offset_y: 0,
            force_same: false,
            wear_ok: false,
        };
        for req in [send, gif] {
            assert_eq!(pipe_timeout(&req), PIPE_TIMEOUT_DEVICE);
        }
        assert_eq!(
            pipe_timeout(&PipeRequest::ReadKeys),
            std::time::Duration::from_secs(30)
        );
        assert_eq!(
            pipe_timeout(&PipeRequest::Status),
            std::time::Duration::from_secs(5)
        );
    }

    use super::*;

    #[test]
    fn set_config_keeps_hub_owned_fields() {
        let cur = Config {
            backup_path: Some("yedek.json".into()),
            wired_write: true,
            ..Config::default()
        };
        // Arayüz bu alanları bilmez ya da eski kopyasını gönderir.
        let mut new = Config {
            backup_path: None,
            wired_write: false,
            autostart: true,
            ..Config::default()
        };
        keep_hub_owned(&mut new, &cur);
        assert_eq!(new.backup_path.as_deref(), Some("yedek.json"));
        assert!(new.wired_write);
        assert!(new.autostart, "kullanıcının ayarı korunur");
        let mut off = Config::default();
        keep_hub_owned(&mut off, &Config::default());
        assert!(!off.wired_write);

        // Arayüz boş profil listesiyle yerel ayar kaydederken arka planda FirstProfile gelmişse ezilmez.
        let imported = Config {
            profiles: vec![crate::config::Profile::default()],
            ..Config::default()
        };
        let mut ui_empty = Config {
            autostart: false,
            ..Config::default()
        };
        keep_hub_owned(&mut ui_empty, &imported);
        assert_eq!(ui_empty.profiles.len(), 1);
        assert!(!ui_empty.autostart);
    }

    #[test]
    fn local_only_config_saves_do_not_trigger_mouse_reevaluation() {
        let base = Config {
            profiles: vec![crate::config::Profile::default()],
            ..Config::default()
        };
        let mut local_edit = base.clone();
        local_edit.autostart = !base.autostart;
        local_edit.battery.notify = false;
        local_edit.osd.duration_ms = 2500;
        local_edit.switch_delay_ms = 1500;
        local_edit.screen.clock_sync = false;
        assert_eq!(
            should_reevaluate_mouse(&base, &local_edit, Some("Varsayılan"), None),
            (false, false)
        );

        let mut dpi_edit = base.clone();
        dpi_edit.profiles[0].report_rate_hz = 2000;
        assert_eq!(
            should_reevaluate_mouse(&base, &dpi_edit, Some("Varsayılan"), None),
            (true, true)
        );

        let mut pin_edit = base.clone();
        pin_edit.pinned_profile = Some("Varsayılan".into());
        assert_eq!(
            should_reevaluate_mouse(&base, &pin_edit, Some("Varsayılan"), None),
            (false, true)
        );

        // Kayıt defteri yazımı başarısız olursa `new.autostart` geri alınır, `autostart_silent` korunur.
        let mut mem_run = autostart::fake::MemoryRun {
            value: None,
            fail_writes: true,
        };
        let mut want_on = Config {
            autostart: true,
            autostart_silent: false,
            ..Config::default()
        };
        let warn = sync_autostart_with_rollback(
            &mut mem_run,
            false,
            &mut want_on,
            std::path::Path::new(r"C:\Program Files\Apex Panel\apexpanel.exe"),
        );
        assert!(warn.is_some());
        assert!(!want_on.autostart, "başarısız Run yazımında autostart geri alınmalı");
        assert!(!want_on.autostart_silent, "sessiz başlatma tercihi korunmalı");
    }

    #[test]
    fn fake_channel_empty_create_nonzero_slot_read_and_local_saves_never_clobber_hardware() {
        use crate::ui::model::EditState;

        let dir =
            std::env::temp_dir().join(format!("apexpanel-hub-noclbr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");

        let (_ev_tx, ev_rx) = mpsc::channel();
        let (dev_tx, dev_rx) = mpsc::channel();
        let cfg = Config::default();
        let mut hub = Hub {
            hwnd: null_mut(),
            alerter: BatteryAlerter::new(&cfg.battery.thresholds),
            screen: ScreenCtl::new(dir.join("screen"), Now::read()),
            clock: ClockCtl::default(),
            cfg,
            cfg_path: cfg_path.clone(),
            exe: PathBuf::new(),
            config_broken: false,
            rx: ev_rx,
            device_tx: Some(dev_tx),
            device: Some(DeviceStatus {
                connected: true,
                mouse_awake: true,
                read_failed: false,
                dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
                active_stage: 2,
                screen: true,
            }),
            battery: Some(85),
            driver_conflict: false,
            driver_leftover: false,
            exit_deadline: None,
            active_profile: None,
            icon: null_mut(),
            icon_key: (None, false),
            tray_ok: false,
            tray_retries: 0,
            pending_notice: None,
            last_error: None,
            settings_child: None,
        };
        let call = |hub: &mut Hub, req: PipeRequest| {
            let (tx, rx) = mpsc::channel();
            hub.on_pipe(req, tx);
            rx.recv().unwrap()
        };

        // 1. Startup + non-mouse setting save on empty config -> 0 ApplyProfile on fake channel.
        hub.evaluate_foreground();
        assert!(dev_rx.try_recv().is_err());
        let mut st = EditState::new(hub.cfg.clone());
        st.set_language(crate::i18n::LanguagePref::ZhCn);
        st.set_battery_notify(false);
        let resp = call(
            &mut hub,
            PipeRequest::SetConfig {
                config: Box::new(st.auto_save_config().unwrap()),
            },
        );
        assert!(resp.ok);
        assert!(dev_rx.try_recv().is_err(), "local-only save must not touch hardware");

        // 2. Nonzero hardware slot (e.g. slot 2) manual ReadMouse -> import_first_profile -> SetConfig -> 0 ApplyProfile.
        let mut st_read = EditState::new(hub.cfg.clone());
        let read_from_slot2 = crate::config::Profile {
            name: "Varsayılan".into(),
            dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
            active_stage: 2,
            report_rate_hz: 2000,
            ..crate::config::Profile::default()
        };
        crate::i18n::with_locale(crate::i18n::Locale::ZhCn, || {
            let imported_name = st_read.import_first_profile(read_from_slot2);
            assert_eq!(imported_name, "默认");
        });
        assert_eq!(st_read.cfg.default_profile, "");
        let resp2 = call(
            &mut hub,
            PipeRequest::SetConfig {
                config: Box::new(st_read.auto_save_config().unwrap()),
            },
        );
        assert!(resp2.ok);
        assert!(matches!(
            dev_rx.try_recv(),
            Ok(DeviceCmd::CancelFirstProfile)
        ));
        assert!(
            dev_rx.try_recv().is_err(),
            "reading nonzero slot into empty config must save locally without rewriting slot 0"
        );

        // 3. Creating first profile on empty config -> SetConfig -> 0 ApplyProfile until user activates/sets default.
        hub.cfg = Config::default();
        let mut st_new = EditState::new(hub.cfg.clone());
        st_new.create_profile("Oyun", None).unwrap();
        assert_eq!(st_new.cfg.default_profile, "");
        let resp3 = call(
            &mut hub,
            PipeRequest::SetConfig {
                config: Box::new(st_new.auto_save_config().unwrap()),
            },
        );
        assert!(resp3.ok);
        assert!(matches!(
            dev_rx.try_recv(),
            Ok(DeviceCmd::CancelFirstProfile)
        ));
        assert!(
            dev_rx.try_recv().is_err(),
            "creating first profile on empty config must not overwrite hardware automatically"
        );

        // 4. Explicit ApplyProfile or explicit set_default + SetConfig dispatches ApplyProfile normally.
        let explicit = call(
            &mut hub,
            PipeRequest::ApplyProfile {
                name: "Oyun".into(),
            },
        );
        assert!(explicit.ok);
        assert!(matches!(
            dev_rx.try_recv(),
            Ok(DeviceCmd::ApplyProfile { profile, slot: 1 }) if profile.name == "Oyun"
        ));

        // 5. Probe read_failed sets status.read_failed and clears hub.last_error on recovery.
        hub.on_event(AppEvent::Device(DeviceStatus {
            connected: true,
            mouse_awake: false,
            read_failed: true,
            screen: true,
            ..DeviceStatus::default()
        }));
        hub.on_event(AppEvent::Error("Fare durumu okunamadı: bozuk 212".into()));
        assert!(hub.status_data().read_failed);
        assert!(hub.status_data().last_error.is_some());
        hub.on_event(AppEvent::Error(String::new()));
        hub.on_event(AppEvent::Device(DeviceStatus {
            connected: true,
            mouse_awake: true,
            read_failed: false,
            dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
            active_stage: 2,
            screen: true,
        }));
        assert!(!hub.status_data().read_failed);
        assert!(hub.status_data().last_error.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn warn_when_at_or_below_highest_threshold() {
        assert!(is_warn(Some(20), &[10, 20]));
        assert!(is_warn(Some(5), &[20, 10]));
        assert!(!is_warn(Some(21), &[20, 10]));
    }

    #[test]
    fn status_carries_last_error() {
        let mut e = None;
        track_error(&mut e, &AppEvent::Battery(Some(50)));
        assert_eq!(e, None);
        track_error(&mut e, &AppEvent::Error("yazılamadı".into()));
        assert_eq!(e.as_deref(), Some("yazılamadı"));
        track_error(&mut e, &AppEvent::DpiStage(1));
        assert_eq!(e.as_deref(), Some("yazılamadı"));
        track_error(&mut e, &AppEvent::ProfileApplied("A".into()));
        assert_eq!(e, None);
    }

    #[test]
    fn no_warn_without_battery_or_thresholds() {
        assert!(!is_warn(None, &[20]));
        assert!(!is_warn(Some(1), &[]));
    }

    #[test]
    fn exit_step_handles_visible_hidden_hung_and_non_child_after_deadline() {
        use crate::winfront::WindowState;

        assert_eq!(
            EXIT_WAIT,
            crate::ui::SHUTDOWN_WAIT + std::time::Duration::from_secs(2)
        );
        let now = std::time::Instant::now();
        let deadline = now + EXIT_WAIT;

        // Süre dolmadan: kapalıysa hemen çık, açıksa bekle.
        assert_eq!(
            exit_step(now, deadline, false, false, WindowState::None),
            ExitStep::Quit
        );
        assert_eq!(
            exit_step(now, deadline, true, true, WindowState::None),
            ExitStep::Wait
        );
        assert_eq!(
            exit_step(now, deadline, true, true, WindowState::Visible),
            ExitStep::Wait
        );
        assert_eq!(
            exit_step(now, deadline, true, true, WindowState::Hung),
            ExitStep::Wait
        );
        assert_eq!(
            exit_step(now, deadline, false, true, WindowState::None),
            ExitStep::Wait
        );

        // Süre dolunca: görünür ve yanıt veren pencere (ör. dosya seçici açık) çıkışı iptal eder.
        assert_eq!(
            exit_step(deadline, deadline, true, true, WindowState::Visible),
            ExitStep::Cancel
        );
        assert_eq!(
            exit_step(deadline, deadline, false, true, WindowState::Visible),
            ExitStep::Cancel
        );

        // Süre dolunca: pencere gizliyken ya da yanıt vermiyorken çocuk süreç öldürülüp çıkılır.
        assert_eq!(
            exit_step(deadline, deadline, true, true, WindowState::None),
            ExitStep::KillChild
        );
        assert_eq!(
            exit_step(deadline, deadline, true, false, WindowState::None),
            ExitStep::KillChild
        );
        assert_eq!(
            exit_step(deadline, deadline, true, true, WindowState::Hung),
            ExitStep::KillChild
        );

        // `--ui` hub'ın çocuğu değilse öldürülmez, hub çıkar.
        assert_eq!(
            exit_step(deadline, deadline, false, true, WindowState::None),
            ExitStep::Quit
        );
        assert_eq!(
            exit_step(deadline, deadline, false, true, WindowState::Hung),
            ExitStep::Quit
        );
        assert_eq!(
            exit_step(deadline, deadline, false, false, WindowState::None),
            ExitStep::Quit
        );
    }

    #[test]
    fn kill_error_texts_match_spec() {
        assert_eq!(
            kill_error_text(KillError::UiRunning),
            "Orijinal Ajazz programı çalışıyor; önce onu kapatın."
        );
        assert_eq!(
            kill_error_text(KillError::Failed),
            "Süreç kapatılamadı. Görev Yöneticisi'nden iot_driver sürecini sonlandırın."
        );
    }

    #[test]
    fn neon_both_startup_first_profile_and_reevaluate_regressions() {
        // P1-5: Active manual profile ("Oyun") must stay untouched on unrelated profile additions,
        // while a real edit to the routed default target ("Varsayılan") must trigger re-evaluation.
        let mut base = Config::default();
        for name in ["Varsayılan", "Oyun"] {
            base.profiles.push(crate::config::Profile {
                name: name.into(),
                ..crate::config::Profile::default()
            });
        }
        let mut unrelated_added = base.clone();
        unrelated_added.profiles.push(crate::config::Profile {
            name: "Turnuva".into(),
            report_rate_hz: 4000,
            ..crate::config::Profile::default()
        });
        assert_eq!(
            should_reevaluate_mouse(&base, &unrelated_added, Some("Oyun"), None),
            (false, false),
            "manual active profile must not be replaced by unrelated profile addition"
        );
        assert_eq!(
            should_reevaluate_mouse(&base, &unrelated_added, Some("Varsayılan"), None),
            (false, false),
            "sleeping/queued target profile must not be re-queued by unrelated profile addition"
        );

        let mut target_edited = base.clone();
        target_edited.profiles[0].debounce_ms = 8;
        assert_eq!(
            should_reevaluate_mouse(&base, &target_edited, Some("Oyun"), None),
            (true, true),
            "editing the routed target profile must re-evaluate even when another profile was manually active"
        );

        // P0-1: Non-empty profiles with cleared default_profile must NOT request FirstProfile on restart,
        // and SetConfig saving a profile cancels any sleeping worker's pending FirstProfile read.
        let mut restart_cfg = Config::default();
        restart_cfg.default_profile.clear();
        restart_cfg.profiles.push(crate::config::Profile {
            name: "FPS".into(),
            ..crate::config::Profile::default()
        });
        assert!(crate::needs_initial_profile(&Config::default()));
        assert!(!crate::needs_initial_profile(&restart_cfg));

        let dir = std::env::temp_dir().join(format!(
            "apexpanel-hub-invalid-def-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");
        let (_ev_tx, ev_rx) = mpsc::channel();
        let (dev_tx, dev_rx) = mpsc::channel();
        let mut bad_cfg = Config {
            default_profile: "X".repeat(45),
            ..Config::default()
        };
        let san_warnings = bad_cfg.sanitize();
        assert!(
            !san_warnings.is_empty() && bad_cfg.default_profile.chars().count() <= 32,
            "Config::sanitize must reject/clamp overlong default_profile"
        );

        let mut hub = Hub {
            hwnd: null_mut(),
            alerter: BatteryAlerter::new(&bad_cfg.battery.thresholds),
            screen: ScreenCtl::new(dir.join("screen"), Now::read()),
            clock: ClockCtl::default(),
            cfg: Config {
                default_profile: "Y".repeat(45),
                ..Config::default()
            },
            cfg_path: cfg_path.clone(),
            exe: PathBuf::from(r"C:\Program Files\Apex Panel\apexpanel.exe"),
            config_broken: false,
            rx: ev_rx,
            device_tx: Some(dev_tx),
            device: None,
            battery: None,
            driver_conflict: false,
            driver_leftover: false,
            exit_deadline: None,
            active_profile: None,
            icon: null_mut(),
            icon_key: (None, false),
            tray_ok: false,
            tray_retries: 0,
            pending_notice: None,
            last_error: None,
            settings_child: None,
        };
        hub.on_event(AppEvent::FirstProfile(crate::config::Profile::default()));
        assert_eq!(hub.cfg.profiles.len(), 1);
        assert!(!hub.cfg.profiles[0].name.is_empty());
        assert!(hub.cfg.profiles[0].name.chars().count() <= 32);

        // Saving non-empty profiles into an empty hub cancels worker's initial-read flag; late FirstProfile is ignored.
        hub.cfg = Config::default();
        let (tx, rx) = mpsc::channel();
        hub.on_pipe(
            PipeRequest::SetConfig {
                config: Box::new(restart_cfg),
            },
            tx,
        );
        assert!(rx.recv().unwrap().ok);
        assert!(matches!(dev_rx.try_recv(), Ok(DeviceCmd::CancelFirstProfile)));
        assert!(dev_rx.try_recv().is_err());
        hub.on_event(AppEvent::FirstProfile(crate::config::Profile {
            name: "".into(),
            report_rate_hz: 8000,
            ..crate::config::Profile::default()
        }));
        assert_eq!(hub.cfg.profiles.len(), 1);
        assert_eq!(hub.cfg.profiles[0].name, "FPS");

        // P1-3: Tray autostart refuses when config_broken and rolls back registry on disk save failure.
        let mut run_mem = autostart::fake::MemoryRun::default();
        hub.config_broken = true;
        assert!(hub.toggle_tray_autostart(&mut run_mem).is_err());
        assert!(run_mem.value.is_none());
        hub.config_broken = false;
        hub.cfg.autostart = false;
        let blocker = cfg_path.with_extension("toml.tmp");
        std::fs::create_dir(&blocker).unwrap();
        assert!(hub.toggle_tray_autostart(&mut run_mem).is_err());
        assert!(!hub.cfg.autostart);
        assert!(run_mem.value.is_none(), "failed disk save must roll back Run entry");
        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(hub.toggle_tray_autostart(&mut run_mem).unwrap(), true);
        assert!(hub.cfg.autostart);
        assert!(run_mem.value.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
