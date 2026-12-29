//! Aygıt işçisi: cihazla konuşan TEK parça. Tüm HID G/Ç'si (okuma, yazma, yedek, pil) bu
//! iş parçacığında yapılır; hub hiç bloklanmaz. İş parçacıkları: işçi + DPI dinleyicisi.
//!
//! Döngü `recv_timeout` ile bir sonraki zamanlayıcıya kadar uyur (orijinal sürücü denetimi en
//! geç 4 sn'de bir; pil 60 sn'de bir, F7 yalnızca alıcı; bağlı değilken 30 sn'de bir yeniden
//! tarama). Fare uyuyorsa (212 okuması `NotReady`) yedek ve yazma ertelenir, bekleyen profil
//! saklanır; fare yeniden görülünce (pil turu, DPI bildirimi, yeni komut) bir kez uygulanır.
//! Orijinal sürücü her yazma yolunun başında taze denetlenir ve her SET'ten hemen önce
//! `GuardedLink` ile yeniden denetlenir.

pub mod backup;
pub mod dpi_listener;
pub mod keys;
pub mod mouse;
pub mod screen;

use crate::config::{self, Profile};
use crate::events::{AppEvent, DeviceCmd, DeviceStatus, EventSink, ScreenEvent, ScreenJob};
use crate::ipc::PipeResponse;
use crate::screen_store;
use apex_hid::{guard, DeviceInfo, DeviceKind, HidError, Transport};
use apex_proto::decode_relay_status;
use dpi_listener::Flags;
use mouse::{ApplyOutcome, DongleLink, GuardedLink, MouseError, MouseLink, WiredLink};
use screen::{DongleScreen, Frame, UploadError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Orijinal sürücü denetim aralığı (en geç): bırakma süresi ≤ 5 sn kalsın diye 4 sn.
const DRIVER_EVERY: Duration = Duration::from_secs(4);
const BATTERY_EVERY: Duration = Duration::from_secs(60);
const SCAN_EVERY: Duration = Duration::from_secs(30);
/// Aygıt G/Ç'si koptuktan sonra yeniden bağlanma denemesi öncesi bekleme.
const RECONNECT_AFTER: Duration = Duration::from_secs(5);
/// Ardışık dinleyici hatalarında yeniden başlatma öncesi bekleme (hızlı döngüyü önler).
const LISTENER_RETRY: Duration = Duration::from_secs(30);
/// Bu kadar yaşayan dinleyici "sağlıklı" sayılır (hata sayacı sıfırlanır).
const LISTENER_HEALTHY: Duration = Duration::from_secs(10);
/// Bekleme alt sınırı (zamanlayıcılar geçmişteyse dönmeyi önler).
const MIN_WAIT: Duration = Duration::from_millis(10);

/// Ekran silmenin aygıtta sürdüğü süre (sn).
const ERASE_SECONDS: u32 = 55;

/// Çıkış istendi: yeni yazma başlamaz; sürmekte olan uygulama tamamlanır.
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// İşçiyi durdurur ve en çok `timeout` bekler. Sürmekte olan `apply`/geri yükleme (profil
/// yuvaları arasında yarım kalmasın diye) bitirilir; sonrasında yeni yazma başlamaz.
/// İşçi zamanında bitti ya da zaten yoksa `true`.
pub fn shutdown(tx: &Sender<DeviceCmd>, timeout: Duration) -> bool {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    let (done_tx, done_rx) = mpsc::channel();
    if tx.send(DeviceCmd::Shutdown(done_tx)).is_err() {
        return true;
    }
    // Gönderici sessizce düşerse (işçi bitti) `Disconnected` döner: bu da bitmiş demektir.
    !matches!(
        done_rx.recv_timeout(timeout),
        Err(RecvTimeoutError::Timeout)
    )
}

/// İşçinin başlangıç bilgisi (config'ten).
pub struct WorkerInit {
    /// Config'teki yedek yolu.
    pub backup_path: Option<String>,
    /// Config'te varsayılan profil yoksa farenin ayarları ilk çalıştırmada okunup bildirilir.
    pub need_first_profile: bool,
    /// Config'teki `wired-write`: kablolu farede ayar yazma (varsayılan kapalı).
    pub wired_write: bool,
}

/// Bekleyen profili ne zaman uygulayabileceğimizi söyleyen saf durum: yalnızca bağlı, fare
/// uyanık ve orijinal sürücü yokken `ready`.
#[derive(Default)]
pub struct Gate {
    pub pending: Option<(Profile, u8)>,
    pub awake: bool,
    pub conflict: bool,
    pub connected: bool,
}

impl Gate {
    /// Yeni istek eskisinin yerini alır (son istek kazanır).
    pub fn set_pending(&mut self, p: Profile, slot: u8) {
        self.pending = Some((p, slot));
    }

    pub fn ready(&self) -> bool {
        self.connected && self.awake && !self.conflict
    }
}

/// `run_pending` sonucu.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Yapılacak iş yok ya da kapı kapalı; aygıta dokunulmadı.
    Idle,
    Applied {
        profile: Profile,
        outcome: ApplyOutcome,
        /// Profili başarısız saymayan uyarılar (ör. özgün tuş matrisine dönülemedi).
        warnings: Vec<String>,
    },
    /// Fare uyuyor: bekleyen profil korundu.
    Asleep,
    /// Aygıt G/Ç'si koptu: bekleyen profil korundu, taşıyıcı yeniden açılmalı.
    Dead(String),
    /// Orijinal sürücü açık: yazma durdu, bekleyen profil korundu, tutamaçlar bırakılmalı.
    Conflict,
    /// Yedek alınamadı: yazma yapılmadı, bekleyen profil korundu.
    BackupFailed(String),
    /// Bağlantı yazmaya kapalı (kablolu, doğrulanmadı): profil atıldı, kullanıcıya bildirilir.
    ReadOnly,
    /// Uygulama başarısız (geçersiz profil, doğrulama uyuşmazlığı): bekleyen profil atıldı.
    Failed(String),
}

/// Yedek yoksa alır; yolu `backup`e yazar.
fn ensure_backup(
    l: &dyn MouseLink,
    backup: &mut Option<String>,
    dir: &Path,
) -> Result<(), MouseError> {
    if let Some(p) = backup::ensure_in(l, backup, dir)? {
        *backup = Some(p.to_string_lossy().into_owned());
    }
    Ok(())
}

/// Bekleyen profili, kapı açıksa uygular: tek hızlı varlık sorgusu -> yedek -> `apply`.
/// SET'lerden önceki taze sürücü denetimi `l`nin (`GuardedLink`) işidir.
pub fn run_pending(
    gate: &mut Gate,
    l: &dyn MouseLink,
    backup: &mut Option<String>,
    dir: &Path,
) -> Step {
    if !gate.ready() || gate.pending.is_none() {
        return Step::Idle;
    }
    if !l.writable() {
        gate.pending = None;
        return Step::ReadOnly;
    }
    let Some((profile, slot)) = gate.pending.take() else {
        return Step::Idle;
    };
    // Yedek aşamasında (okuma) hata: profil korunur.
    let early = |gate: &mut Gate, p: Profile, e: MouseError| {
        gate.pending = Some((p, slot));
        match e {
            MouseError::Asleep => {
                gate.awake = false;
                Step::Asleep
            }
            MouseError::Dead(m) => Step::Dead(m),
            MouseError::Driver => Step::Conflict,
            MouseError::Failed(m) => Step::BackupFailed(m),
        }
    };
    // Yavaş yedekten (~9 sn) önce tek hızlı varlık sorgusu.
    if let Err(e) = mouse::read_211(l) {
        return early(gate, profile, e);
    }
    if let Err(e) = ensure_backup(l, backup, dir) {
        return early(gate, profile, e);
    }
    // Yuvaya ilk geçişte, o yuvada ilk SET 83'ten önce 211'i yedeğe ek kayıt olarak yaz.
    let path = backup.clone().map(PathBuf::from);
    let mut record = |s: u8, raw: &[u8; 64]| match &path {
        Some(p) => backup::record_slot_211(p, s, raw),
        None => Ok(()),
    };
    // Tuş matrisi: yuvanın özgün matrisi yedekte yoksa ilk tuş yazımından önce eklenir (eklenemezse
    // tuşlara dokunulmaz); profilin `keys` alanı boşsa yedekteki özgün matris geri getirilir.
    let mut record_keys = |s: u8, raw: &[u8; 64]| match &path {
        Some(p) => backup::record_slot_208(p, s, raw),
        None => Err(MouseError::Failed(
            "Yedek yolu yok; tuşlara dokunulmadı".into(),
        )),
    };
    // Özgün matrise dönüş yalnızca ApexPanel'in daha önce tuş yazdığı yuvalarda yapılır.
    let mut hooks = keys::KeyHooks::new(
        &mut record_keys,
        path.as_deref()
            .and_then(|p| backup::original_keys_to_restore(p, slot)),
    );
    match mouse::apply_observed(l, &profile, slot, &mut record, &mut hooks) {
        Ok(outcome) => Step::Applied {
            profile,
            outcome,
            warnings: hooks.warnings,
        },
        Err(MouseError::Failed(m)) => Step::Failed(m),
        // Uyku, kopma, sürücü: profil korunur (yeniden uygulama farkı yeniden çıkarır).
        Err(e) => early(gate, profile, e),
    }
}

/// İşi kare listesine çevirir: (katman, kareler). GIF burada okunur.
fn job_frames(job: ScreenJob) -> Result<(u8, Vec<Frame>), UploadError> {
    match job {
        ScreenJob::Layer { layer, rgb } => Ok((layer, vec![Frame { rgb, delay_ms: 0 }])),
        ScreenJob::Gif {
            path,
            fit,
            quality,
            zoom,
            offset_x,
            offset_y,
        } => {
            let frames = apex_screen::load_gif(Path::new(&path), fit, zoom, offset_x, offset_y)
                .map_err(UploadError::Invalid)?;
            let frames = apex_screen::decimate_frames(frames, quality);
            if frames.len() < 2 {
                return Err(UploadError::Invalid(
                    "GIF en az 2 kare olmalı (tek karelik GIF sabit resim olarak gönderilir)".into(),
                ));
            }
            let frames = frames
                .into_iter()
                .map(|(rgb, delay_ms)| Frame { rgb, delay_ms })
                .collect();
            Ok((0, frames))
        }
        // `erase_job`a gider, buraya gelmez.
        ScreenJob::Erase => Err(UploadError::Invalid("Silmede kare yok".into())),
    }
}

/// Yükleme sürerken durdurma nedeni. `removed`: dinleyici alıcının koptuğunu bildirdi.
fn abort_reason(shutting_down: bool, removed: bool) -> Option<UploadError> {
    if shutting_down {
        Some(UploadError::Aborted)
    } else if removed {
        Some(UploadError::Device(
            "Stand bağlantısı koptu; yükleme durduruldu".into(),
        ))
    } else {
        None
    }
}

/// İlk çalıştırma profili: yedekten sonra farenin o anki ayarları, YALNIZCA etkin yuva 0 ise
/// (öteki yuvada "Varsayılan" yanlış yuvadan okunurdu); değilse `None` (ertelenir).
pub fn first_profile(
    l: &dyn MouseLink,
    backup: &mut Option<String>,
    dir: &Path,
) -> Result<Option<Profile>, MouseError> {
    ensure_backup(l, backup, dir)?;
    let (p, r211, _) = mouse::read_profile(l)?;
    Ok((r211[8] == 0).then_some(p))
}

struct Listener {
    handle: JoinHandle<()>,
    stop: Arc<AtomicBool>,
    started: Instant,
}

struct Worker {
    rx: Receiver<DeviceCmd>,
    sink: EventSink,
    flags: Arc<Flags>,
    gate: Gate,
    link: Option<Box<dyn MouseLink>>,
    info: Option<DeviceInfo>,
    listener: Option<Listener>,
    listener_fails: u32,
    backup_path: Option<String>,
    need_first: bool,
    wired_write: bool,
    status: DeviceStatus,
    probe_error_active: bool,
    last_error: Option<String>,
    next_driver: Instant,
    /// Son bildirilen "yalnızca iot_driver açık" durumu.
    leftover: bool,
    next_scan: Instant,
    next_battery: Instant,
    next_listener: Instant,
}

/// İşçiyi başlatır; hub bu kanaldan komut yollar, sonuçlar `sink` ile gelir. İşçi kanalın
/// göndericisini TUTMAZ: hub'ın göndericisi düşünce işçi kapanır.
pub fn spawn(sink: EventSink, init: WorkerInit) -> Sender<DeviceCmd> {
    let (tx, rx) = mpsc::channel();
    // Worker (içindeki `dyn MouseLink` Send değil) iş parçacığının içinde kurulur.
    let _ = std::thread::Builder::new()
        .name("apexpanel-device".into())
        .stack_size(512 * 1024)
        .spawn(move || {
            let now = Instant::now();
            Worker {
                rx,
                sink,
                flags: Arc::new(Flags::default()),
                gate: Gate::default(),
                link: None,
                info: None,
                listener: None,
                listener_fails: 0,
                backup_path: init.backup_path,
                need_first: init.need_first_profile,
                wired_write: init.wired_write,
                status: DeviceStatus::default(),
                probe_error_active: false,
                last_error: None,
                next_driver: now,
                leftover: false,
                next_scan: now,
                next_battery: now,
                next_listener: now,
            }
            .run();
        });
    tx
}

impl Worker {
    fn run(mut self) {
        self.check_driver();
        if !self.gate.conflict {
            self.connect();
        }
        let mut done = None;
        loop {
            match self.rx.recv_timeout(self.wait()) {
                Ok(DeviceCmd::Shutdown(d)) => {
                    done = Some(d);
                    break;
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Dinleyicinin bayrakları (DPI bildirimi, çıkarılma) her uyanışta işlenir.
            if self.flags.rescan.swap(false, Ordering::SeqCst) {
                self.handle(DeviceCmd::Rescan);
            }
            if self.flags.seen.swap(false, Ordering::SeqCst) {
                self.on_mouse_seen();
            }
            self.periodic();
        }
        self.release();
        if let Some(d) = done {
            let _ = d.send(());
        }
    }

    /// Bir sonraki zamanlayıcıya kalan süre (sürücü denetimi her zaman en geç 4 sn'de).
    fn wait(&self) -> Duration {
        let mut next = self.next_driver;
        if !self.gate.conflict {
            next = next.min(if self.link.is_some() {
                self.next_battery
            } else {
                self.next_scan
            });
        }
        next.saturating_duration_since(Instant::now())
            .clamp(MIN_WAIT, DRIVER_EVERY)
    }

    fn handle(&mut self, cmd: DeviceCmd) {
        match cmd {
            DeviceCmd::ApplyProfile { profile, slot } => {
                self.gate.set_pending(profile, slot);
                self.try_pending();
            }
            DeviceCmd::ReadSettings(reply) => {
                let r = self.read_settings();
                let _ = reply.send(crate::ipc::PipeResponse::from_data(r));
            }
            DeviceCmd::ReadKeys(reply) => {
                let r = self.read_keys();
                let _ = reply.send(crate::ipc::PipeResponse::from_data(r));
            }
            DeviceCmd::RestoreBackup(reply) => {
                let r = self.restore_backup().map(|w| {
                    if w.is_empty() {
                        crate::ipc::PipeResponse::ok_empty()
                    } else {
                        crate::ipc::PipeResponse::ok(serde_json::json!({ "warnings": w }))
                    }
                });
                let _ = reply.send(r.unwrap_or_else(crate::ipc::PipeResponse::err));
            }
            DeviceCmd::Screen(job) => self.screen_job(job),
            DeviceCmd::ClockSync(reply) => {
                let r = self.clock_sync();
                match (reply, r) {
                    (Some(reply), Ok(())) => {
                        let _ = reply.send(PipeResponse::ok_empty());
                    }
                    (Some(reply), Err(e)) => {
                        let _ = reply.send(PipeResponse::err(e.to_string()));
                    }
                    // Kablolu farede ekran yok: kendiliğinden eşitlemede hata sayılmaz.
                    (None, Ok(()) | Err(UploadError::NotDongle)) => {}
                    (None, Err(e)) => {
                        self.sink
                            .send(AppEvent::Screen(ScreenEvent::ClockFailed(format!(
                                "Saat eşitlenemedi: {e}"
                            ))))
                    }
                }
            }
            DeviceCmd::Rescan => {
                self.check_driver();
                if !self.gate.conflict {
                    self.rescan();
                }
            }
            DeviceCmd::CancelFirstProfile => {
                self.need_first = false;
            }
            DeviceCmd::Shutdown(_) => {}
        }
    }

    fn on_mouse_seen(&mut self) {
        if self.gate.connected && !self.gate.awake && !self.gate.conflict {
            self.wake_up();
        }
    }

    fn periodic(&mut self) {
        let now = Instant::now();
        if now >= self.next_driver {
            self.check_driver();
        }
        if self.gate.conflict {
            return;
        }
        if self.link.is_none() {
            if now >= self.next_scan {
                self.rescan();
            }
            return;
        }
        if now >= self.next_battery {
            self.battery_tick();
        }
        self.ensure_listener();
    }

    // ---- sürücü bekçisi ----

    /// Orijinal sürücü durumunu TAZE denetler; değişimde tutamaçları bırakır ya da yeniden bağlanır.
    fn check_driver(&mut self) {
        self.next_driver = Instant::now() + DRIVER_EVERY;
        let running = guard::original_driver_running();
        let leftover = running && guard::leftover_helper_only();
        if leftover != self.leftover {
            self.leftover = leftover;
            self.sink.send(AppEvent::DriverLeftover(leftover));
        }
        if running == self.gate.conflict {
            return;
        }
        self.gate.conflict = running;
        self.sink.send(AppEvent::DriverConflict(running));
        if running {
            self.release();
            self.emit_status();
        } else {
            self.connect();
        }
    }

    /// Yazma yollarının başlangıcı: taze sürücü denetimi, sonra kapı açık mı (bağlı, çakışma yok).
    fn write_allowed(&mut self) -> bool {
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            return false;
        }
        self.check_driver();
        self.gate.connected && !self.gate.conflict
    }

    // ---- bağlantı ----

    fn emit_status(&mut self) {
        self.status.screen = self.info.as_ref().map(|i| i.kind) == Some(DeviceKind::Dongle);
        self.status.connected = self.gate.connected;
        self.status.mouse_awake = self.gate.awake;
        self.sink.send(AppEvent::Device(self.status.clone()));
    }

    /// Tüm tutamaçları bırakır: önce dinleyiciye dur denir, taşıyıcı kapatılır, sonra dinleyici
    /// beklenir (okuma zaman aşımı 500 ms).
    fn release(&mut self) {
        let listener = self.listener.take();
        if let Some(l) = &listener {
            l.stop.store(true, Ordering::SeqCst);
        }
        self.link = None;
        self.info = None;
        if let Some(l) = listener {
            let _ = l.handle.join();
        }
        self.gate.connected = false;
        self.gate.awake = false;
        self.probe_error_active = false;
        self.status = DeviceStatus::default();
    }

    /// Aygıt G/Ç'si koptu: bırak, kısa süre sonra yeniden dene.
    fn lost(&mut self) {
        self.release();
        self.next_scan = Instant::now() + RECONNECT_AFTER;
        self.emit_status();
    }

    fn connect(&mut self) {
        self.next_scan = Instant::now() + SCAN_EVERY;
        if self.gate.conflict {
            return;
        }
        let devs = apex_hid::list().unwrap_or_default();
        let found = devs
            .iter()
            .find(|d| d.kind == DeviceKind::Dongle)
            .or_else(|| devs.iter().find(|d| d.kind == DeviceKind::WiredMouse))
            .cloned();
        let opened = found.and_then(|info| Transport::open(&info).ok().map(|t| (info, t)));
        let Some((info, t)) = opened else {
            self.release();
            self.emit_status();
            return;
        };
        let inner: Box<dyn MouseLink> = match info.kind {
            DeviceKind::Dongle => Box::new(DongleLink(t)),
            DeviceKind::WiredMouse => Box::new(WiredLink::new(t, self.wired_write)),
        };
        self.link = Some(Box::new(GuardedLink::new(
            inner,
            Box::new(guard::original_driver_running),
        )));
        self.info = Some(info);
        self.gate.connected = true;
        self.gate.awake = false;
        self.next_battery = Instant::now();
        self.next_listener = Instant::now();
        self.listener_fails = 0;
        self.ensure_listener();
        self.wake_up();
    }

    /// Yeniden tarama: aygıt yolu hâlâ duruyorsa taşıyıcının sağlam olduğu hafif bir röle
    /// sorgusuyla doğrulanır (aynı yola dönen stand'da ölü tutamaç yenilenir); yoksa bırakılıp
    /// yeniden aranır.
    fn rescan(&mut self) {
        self.next_scan = Instant::now() + SCAN_EVERY;
        let Some(cur) = self.info.clone() else {
            self.connect();
            return;
        };
        match apex_hid::list() {
            Ok(devs) if devs.iter().any(|d| d.path == cur.path) => {
                let dead = matches!(
                    self.link.as_deref().and_then(|l| l.relay_status()),
                    Some(Err(HidError::Timeout
                        | HidError::Hid(_)
                        | HidError::NotFound))
                );
                if dead {
                    self.release();
                    self.connect();
                } else {
                    self.ensure_listener();
                }
            }
            Ok(_) => {
                self.release();
                self.connect();
            }
            Err(_) => {}
        }
    }

    /// DPI dinleyicisini sağlar. Biten dinleyici ilk seferde hemen, ardışık hatalarda 30 sn
    /// gecikmeyle yeniden başlatılır.
    fn ensure_listener(&mut self) {
        let Some(info) = &self.info else { return };
        if info.kind != DeviceKind::Dongle {
            return;
        }
        if let Some(l) = &self.listener {
            if !l.handle.is_finished() {
                return;
            }
            if l.started.elapsed() >= LISTENER_HEALTHY {
                self.listener_fails = 0;
            } else {
                self.listener_fails += 1;
            }
            self.next_listener = Instant::now()
                + if self.listener_fails > 1 {
                    LISTENER_RETRY
                } else {
                    Duration::ZERO
                };
            if let Some(old) = self.listener.take() {
                let _ = old.handle.join();
            }
        }
        if Instant::now() < self.next_listener {
            return;
        }
        let Some(vi) = apex_hid::list_vendor_inputs()
            .ok()
            .and_then(|v| v.into_iter().find(dpi_listener::is_dpi_interface))
        else {
            self.listener_fails += 1;
            self.next_listener = Instant::now() + LISTENER_RETRY;
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(handle) =
            dpi_listener::spawn(vi, stop.clone(), self.sink.clone(), self.flags.clone())
        {
            self.listener = Some(Listener {
                handle,
                stop,
                started: Instant::now(),
            });
        }
    }

    // ---- fare varlığı ----

    /// Etkin yuvayı okuyarak fareyi yoklar; durumu ve DPI kademelerini günceller.
    fn probe(&mut self) -> bool {
        let Some(link) = self.link.as_deref() else {
            return false;
        };
        match mouse::read_profile(link) {
            Ok((p, _, _)) => {
                self.gate.awake = true;
                self.status.read_failed = false;
                self.status.dpi_stages = p.dpi_stages;
                self.status.active_stage = p.active_stage;
                if self.probe_error_active {
                    self.probe_error_active = false;
                    self.last_error = None;
                    self.sink.send(AppEvent::Error(String::new()));
                }
                true
            }
            Err(MouseError::Asleep) => {
                self.gate.awake = false;
                self.status.read_failed = false;
                false
            }
            Err(MouseError::Dead(_)) => {
                self.lost();
                false
            }
            Err(MouseError::Driver) => {
                self.gate.awake = false;
                self.status.read_failed = false;
                self.check_driver();
                false
            }
            Err(MouseError::Failed(m)) => {
                self.gate.awake = false;
                self.status.read_failed = true;
                self.probe_error_active = true;
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not read mouse status: {m}"),
                    crate::i18n::Locale::ZhCn => format!("无法读取鼠标状态：{m}"),
                    crate::i18n::Locale::Tr => format!("Fare durumu okunamadı: {m}"),
                };
                self.report(msg);
                false
            }
        }
    }

    /// Fare uyanık mı diye bakar; uyanıksa durumu bildirir, ilk çalıştırmayı ve bekleyen
    /// profili işler.
    fn wake_up(&mut self) {
        let awake = self.probe();
        if !self.gate.connected {
            return;
        }
        self.emit_status();
        if awake {
            self.first_run();
            self.try_pending();
        }
    }

    fn report(&mut self, msg: String) {
        if self.last_error.as_ref() != Some(&msg) {
            self.last_error = Some(msg.clone());
            self.sink.send(AppEvent::Error(msg));
        }
    }

    /// Yedek yolu değiştiyse hub'a bildirir.
    fn note_backup(&mut self, before: &Option<String>) {
        if &self.backup_path != before {
            if let Some(p) = &self.backup_path {
                self.sink.send(AppEvent::BackupSaved(p.clone()));
            }
        }
    }

    fn app_dir() -> PathBuf {
        config::app_dir()
    }

    /// İlk çalıştırma: yedekten sonra farenin o anki ayarları "Varsayılan" profil olarak
    /// bildirilir; yalnızca etkin yuva 0 iken (değilse sonraki uyanışta/pil turunda yeniden denenir).
    fn first_run(&mut self) {
        if !self.need_first || !self.gate.ready() || !self.write_allowed() {
            return;
        }
        let before = self.backup_path.clone();
        let Some(link) = self.link.as_deref() else {
            return;
        };
        let r = first_profile(link, &mut self.backup_path, &Self::app_dir());
        self.note_backup(&before);
        match r {
            Ok(Some(p)) => {
                self.need_first = false;
                self.sink.send(AppEvent::FirstProfile(p));
            }
            Ok(None) => {}
            Err(e) => self.on_error(
                e,
                crate::i18n::pick(
                    "Could not read initial mouse settings",
                    "首次读取鼠标参数失败",
                    "Fare ayarları ilk kez okunamadı",
                ),
            ),
        }
    }

    /// Ortak hata işleme: uyku, kopma ve sürücü durumu günceller, geçersiz cevap bildirilir.
    fn on_error(&mut self, e: MouseError, ctx: &str) {
        match e {
            MouseError::Asleep => {
                self.gate.awake = false;
                self.status.read_failed = false;
                self.emit_status();
            }
            MouseError::Dead(_) => self.lost(),
            MouseError::Driver => self.check_driver(),
            MouseError::Failed(m) => {
                self.status.read_failed = true;
                self.probe_error_active = true;
                self.emit_status();
                self.report(format!("{ctx}: {m}"));
            }
        }
    }

    fn try_pending(&mut self) {
        if self.gate.pending.is_none() || !self.write_allowed() {
            return;
        }
        if !self.gate.awake {
            // Tek hızlı varlık sorgusu; uyuyorsa profil bekler.
            if !self.probe() {
                if self.gate.connected {
                    self.emit_status();
                }
                return;
            }
            self.emit_status();
        }
        self.first_run();
        // İlk çalıştırma yedeği saniyeler sürebilir: yazmadan önce yeniden taze denetim.
        if !self.write_allowed() || !self.gate.ready() {
            return;
        }
        let before = self.backup_path.clone();
        let Some(link) = self.link.as_deref() else {
            return;
        };
        let step = run_pending(
            &mut self.gate,
            link,
            &mut self.backup_path,
            &Self::app_dir(),
        );
        self.note_backup(&before);
        match step {
            Step::Idle => {}
            Step::Applied {
                profile, warnings, ..
            } => {
                self.last_error = None;
                self.status.dpi_stages = profile.dpi_stages.clone();
                self.status.active_stage = profile.active_stage;
                self.emit_status();
                self.sink.send(AppEvent::ProfileApplied(profile.name));
                for w in warnings {
                    self.report(w);
                }
            }
            Step::Asleep => self.emit_status(),
            Step::Dead(_) => self.lost(),
            Step::Conflict => self.check_driver(),
            Step::ReadOnly => self.report(mouse::wired_write_msg().to_string()),
            Step::BackupFailed(m) => {
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Backup failed; profile was not written: {m}"),
                    crate::i18n::Locale::ZhCn => format!("备份失败，未向鼠标写入配置：{m}"),
                    crate::i18n::Locale::Tr => format!("Yedek alınamadı, profil yazılmadı: {m}"),
                };
                self.report(msg);
            }
            Step::Failed(m) => {
                let msg = match crate::i18n::locale() {
                    crate::i18n::Locale::En => format!("Could not apply profile: {m}"),
                    crate::i18n::Locale::ZhCn => format!("无法应用配置：{m}"),
                    crate::i18n::Locale::Tr => format!("Profil uygulanamadı: {m}"),
                };
                self.report(msg);
            }
        }
    }

    // ---- pil ----

    fn battery_tick(&mut self) {
        self.next_battery = Instant::now() + BATTERY_EVERY;
        if !self.gate.awake {
            // Uyuyan fareyi pil turunda yoklarız: uyandıysa bekleyen profil uygulanır.
            self.wake_up();
            if !self.gate.connected {
                return;
            }
        } else {
            if self.need_first {
                self.first_run();
            }
            if self.gate.pending.is_some() {
                self.try_pending();
            }
            if !self.gate.connected {
                return;
            }
        }
        let pct = if self.gate.awake {
            match self.link.as_deref().and_then(|l| l.relay_status()) {
                Some(Ok(r)) => decode_relay_status(&r).ok().map(|s| s.battery_percent),
                Some(Err(HidError::Timeout | HidError::Hid(_) | HidError::NotFound)) => {
                    // Kopmuş ya da zehirlenmiş taşıyıcı: bırak, yeniden bağlan.
                    self.lost();
                    return;
                }
                _ => None,
            }
        } else {
            // Fare kapalıyken F7[2]'nin anlamı bilinmiyor.
            None
        };
        self.sink.send(AppEvent::Battery(pct));
    }

    // ---- stand ekranı ----

    /// Yükleme: işçiyi bitene dek meşgul eder; iptal (çıkış, alıcı kopması) her 64 pakette,
    /// orijinal sürücü de aynı aralıkla denetlenir.
    fn screen_job(&mut self, job: ScreenJob) {
        let mut preview = None;
        let result = match job {
            ScreenJob::Erase => self.erase_job(),
            job => self.upload_job(job, &mut preview),
        };
        self.sink.send(AppEvent::Screen(ScreenEvent::Done {
            result: result.as_ref().map(|_| ()).map_err(|e| e.to_string()),
            preview,
        }));
        match result {
            Err(UploadError::Device(_)) => self.lost(),
            Err(UploadError::DriverRunning) => self.check_driver(),
            _ => {}
        }
    }

    fn upload_job(
        &mut self,
        job: ScreenJob,
        preview: &mut Option<Vec<u8>>,
    ) -> Result<(), UploadError> {
        let (layer, frames) = job_frames(job)?;
        *preview = frames.first().map(|f| f.rgb.clone());
        // GIF okuma saniyeler sürebilir: yazma kapısı ondan sonra.
        if !self.write_allowed() {
            return Err(self.screen_refusal());
        }
        let link = self.link.as_deref().ok_or_else(|| self.screen_refusal())?;
        let dongle = DongleScreen::new(link)?;
        let flags = &self.flags;
        let sink = &self.sink;
        screen::upload(
            &dongle,
            layer,
            &frames,
            &|| {
                abort_reason(
                    SHUTTING_DOWN.load(Ordering::SeqCst),
                    flags.rescan.load(Ordering::SeqCst),
                )
            },
            &std::thread::sleep,
            &mut |p| sink.send(AppEvent::Screen(ScreenEvent::Progress(p))),
        )
    }

    /// Siler ve aygıt bitirene dek işçiyi (dolayısıyla öteki aygıt trafiğini) bekletir.
    fn erase_job(&mut self) -> Result<(), UploadError> {
        if !self.write_allowed() {
            return Err(self.screen_refusal());
        }
        let link = self.link.as_deref().ok_or_else(|| self.screen_refusal())?;
        screen::erase(&DongleScreen::new(link)?)?;
        for s in 0..ERASE_SECONDS {
            // Beklemeyi yalnız çıkış keser: `rescan` ilgisiz bir USB aygıtıyla da kalkar ve
            // flash silinirken alıcıya trafik gitmemeli.
            if let Some(e) = abort_reason(SHUTTING_DOWN.load(Ordering::SeqCst), false) {
                return Err(e);
            }
            self.sink.send(AppEvent::Screen(ScreenEvent::Progress(
                (s * 100 / ERASE_SECONDS) as u8,
            )));
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    fn clock_sync(&mut self) -> Result<(), UploadError> {
        if !self.write_allowed() {
            return Err(self.screen_refusal());
        }
        let link = self.link.as_deref().ok_or_else(|| self.screen_refusal())?;
        let r = DongleScreen::new(link)
            .and_then(|d| screen::set_clock(&d, &screen_store::local_now().0));
        if matches!(r, Err(UploadError::Device(_))) {
            self.lost();
        }
        r
    }

    /// Ekrana yazılamama nedeni.
    fn screen_refusal(&self) -> UploadError {
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            UploadError::Aborted
        } else if self.gate.conflict {
            UploadError::DriverRunning
        } else {
            UploadError::Invalid(
                crate::i18n::pick("Dock is not connected", "底座未连接", "Stand bağlı değil").into(),
            )
        }
    }

    // ---- hub komutları ----

    fn usable(&self) -> Result<&dyn MouseLink, String> {
        if self.gate.conflict {
            return Err(crate::i18n::pick(
                "Official AJAZZ driver is open; device released",
                "黑爵官方驱动已打开，已释放设备控制权",
                "Orijinal AJAZZ sürücüsü açık; aygıt bırakıldı",
            )
            .into());
        }
        self.link.as_deref().ok_or_else(|| {
            crate::i18n::pick("Dock is not connected", "底座未连接", "Stand bağlı değil").to_string()
        })
    }

    fn read_settings(&mut self) -> Result<Profile, String> {
        let link = self.usable()?;
        match mouse::read_profile(link) {
            Ok((p, _, _)) => Ok(p),
            Err(e) => {
                let text = e.to_string();
                self.on_error(
                    e,
                    crate::i18n::pick(
                        "Could not read settings",
                        "无法读取参数",
                        "Ayarlar okunamadı",
                    ),
                );
                Err(text)
            }
        }
    }

    fn read_keys(&mut self) -> Result<serde_json::Value, String> {
        let link = self.usable()?;
        match keys::read_active_user_keys(link) {
            Ok(k) => Ok(keys::keys_json(&k)),
            Err(e) => {
                let text = e.to_string();
                self.on_error(
                    e,
                    crate::i18n::pick(
                        "Could not read button bindings",
                        "无法读取按键映射",
                        "Tuş atamaları okunamadı",
                    ),
                );
                Err(text)
            }
        }
    }

    /// Başarıda geri yüklenemeyen parçaların uyarıları (ör. eski yedekte tuş matrisi yok).
    fn restore_backup(&mut self) -> Result<Vec<String>, String> {
        if !self.write_allowed() {
            return Err(self.usable().err().unwrap_or_else(|| {
                crate::i18n::pick("Dock is not connected", "底座未连接", "Stand bağlı değil").into()
            }));
        }
        let path = self
            .backup_path
            .clone()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| {
                crate::i18n::pick(
                    "No backup available to restore",
                    "没有可恢复的备份文件",
                    "Geri yüklenecek yedek yok",
                )
                .to_string()
            })?;
        // Yazma kapısı: yedek var (yukarıda doğrulandı); yazmadan önce tek hızlı varlık sorgusu.
        let link = self.usable()?;
        if !link.writable() {
            let msg = mouse::wired_write_msg().to_string();
            self.report(msg.clone());
            return Err(msg);
        }
        let r = mouse::read_211(link).and_then(|_| backup::restore_from(link, &path));
        match r {
            Ok(warnings) => {
                // Geri yüklenen ayarların üstüne eski bekleyen profil yazılmasın.
                self.gate.pending = None;
                // Etkin yuva değişmiş olabilir: durumu yenile.
                self.probe();
                self.emit_status();
                Ok(warnings)
            }
            Err(e) => {
                let text = e.to_string();
                self.on_error(
                    e,
                    crate::i18n::pick(
                        "Could not restore backup",
                        "无法恢复备份",
                        "Yedek geri yüklenemedi",
                    ),
                );
                Err(text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mouse::fake::*;
    use super::*;

    #[test]
    fn upload_stops_on_exit_or_unplug() {
        assert_eq!(abort_reason(false, false), None);
        assert_eq!(abort_reason(true, true), Some(UploadError::Aborted));
        // Kopma aygıt hatasıdır: işçi bağlantıyı bırakır.
        assert!(matches!(
            abort_reason(false, true),
            Some(UploadError::Device(_))
        ));
    }

    #[test]
    fn job_frames_keeps_layer_and_reports_broken_gif() {
        let (layer, frames) = job_frames(ScreenJob::Layer {
            layer: 3,
            rgb: vec![1; 9],
        })
        .unwrap();
        assert_eq!((layer, frames.len(), frames[0].rgb.len()), (3, 1, 9));
        let missing = job_frames(ScreenJob::Gif {
            path: "yok-boyle-bir-dosya.gif".into(),
            fit: apex_screen::Fit::Contain,
            quality: apex_screen::GifQuality::Full,
            zoom: 100,
            offset_x: 0,
            offset_y: 0,
        });
        assert!(matches!(missing, Err(UploadError::Invalid(_))));
    }

    #[test]
    fn job_frames_rejects_single_frame_gif() {
        let t = Tmp::new("single-gif");
        let path = t.0.join("tek.gif");
        let mut gif = Vec::new();
        gif.extend_from_slice(b"GIF89a");
        gif.extend_from_slice(&1u16.to_le_bytes());
        gif.extend_from_slice(&1u16.to_le_bytes());
        gif.extend_from_slice(&[0xF0, 0, 0, 0, 0, 0, 255, 255, 255]);
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
        gif.extend_from_slice(&[2, 2, 0x44, 0x01, 0, 0x3B]);
        std::fs::write(&path, gif).unwrap();
        let r = job_frames(ScreenJob::Gif {
            path: path.to_string_lossy().into_owned(),
            fit: apex_screen::Fit::Contain,
            quality: apex_screen::GifQuality::Full,
            zoom: 100,
            offset_x: 0,
            offset_y: 0,
        });
        assert!(matches!(r, Err(UploadError::Invalid(_))), "{:?}", r.err());
    }

    fn profile(name: &str, rate: u32) -> Profile {
        Profile {
            name: name.into(),
            dpi_stages: vec![800, 1600, 3200],
            active_stage: 0,
            report_rate_hz: rate,
            debounce_ms: 4,
            lift_cutoff: 1,
            angle_snap: false,
            sleep_s: None,
            keys: Vec::new(),
        }
    }

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p =
                std::env::temp_dir().join(format!("apexpanel-dev-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ready_gate() -> Gate {
        Gate {
            connected: true,
            awake: true,
            ..Gate::default()
        }
    }

    #[test]
    fn pending_profile_applied_once_when_mouse_wakes() {
        let t = Tmp::new("wake");
        let m = FakeMouse::new();
        let mut backup = None;
        let mut gate = ready_gate();
        gate.set_pending(profile("Oyun", 500), 1);

        // Fare uyuyor: tek varlık sorgusu, yedek ve yazma yok, profil korunur.
        m.set_asleep(true);
        assert_eq!(run_pending(&mut gate, &m, &mut backup, &t.0), Step::Asleep);
        assert_eq!(m.calls(), 1);
        assert!(m.sets().is_empty());
        assert!(!gate.awake && gate.pending.is_some());
        assert!(
            std::fs::read_dir(&t.0).unwrap().next().is_none(),
            "yedek ertelendi"
        );

        // Uyanık görünene dek kapı kapalı: aygıta dokunulmaz.
        assert_eq!(run_pending(&mut gate, &m, &mut backup, &t.0), Step::Idle);
        assert_eq!(m.calls(), 1);

        // Fare uyandı: bir kez uygulanır, sonra bir daha değil.
        m.set_asleep(false);
        gate.awake = true;
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(
            matches!(&step, Step::Applied { profile, .. } if profile.name == "Oyun"),
            "{step:?}"
        );
        assert!(gate.pending.is_none());
        assert!(backup.is_some(), "ilk yazmadan önce yedek alındı");
        let sets = m.sets();
        assert_eq!(sets[0], 5, "önce yuva değişir");
        assert!(sets.iter().all(|c| [5, 83, 84].contains(c)));
        let n = m.calls();
        assert_eq!(run_pending(&mut gate, &m, &mut backup, &t.0), Step::Idle);
        assert_eq!(m.calls(), n);
    }

    #[test]
    fn driver_conflict_releases_and_blocks_writes() {
        let t = Tmp::new("conflict");
        let m = FakeMouse::new();
        let mut backup = None;
        let mut gate = ready_gate();
        gate.conflict = true;
        gate.set_pending(profile("Oyun", 500), 1);
        assert!(!gate.ready());
        assert_eq!(run_pending(&mut gate, &m, &mut backup, &t.0), Step::Idle);
        assert_eq!(m.calls(), 0, "çakışmada aygıta hiç dokunulmaz");
        assert!(gate.pending.is_some(), "profil bekletilir");

        // Sürücü kapandı: bekleyen profil uygulanır.
        gate.conflict = false;
        assert!(matches!(
            run_pending(&mut gate, &m, &mut backup, &t.0),
            Step::Applied { .. }
        ));
        assert!(!m.sets().is_empty());
    }

    #[test]
    fn newest_pending_wins() {
        let mut gate = ready_gate();
        gate.set_pending(profile("A", 500), 1);
        gate.set_pending(profile("B", 250), 1);
        assert_eq!(gate.pending.as_ref().unwrap().0.name, "B");
    }

    #[test]
    fn apply_refused_without_backup() {
        let t = Tmp::new("nobackup");
        // Yedek klasörü oluşturulamaz (üst yol bir dosya): hiç SET gitmemeli.
        let file = t.0.join("dosya");
        std::fs::write(&file, "x").unwrap();
        let m = FakeMouse::new();
        let mut backup = None;
        let mut gate = ready_gate();
        gate.set_pending(profile("Oyun", 500), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &file.join("alt"));
        assert!(matches!(step, Step::BackupFailed(_)), "{step:?}");
        assert!(m.sets().is_empty(), "yedeksiz yazma yapılmaz");
        assert!(backup.is_none());
        assert!(gate.pending.is_some(), "profil korunur");
    }

    #[test]
    fn existing_backup_is_not_retaken() {
        let t = Tmp::new("have");
        let m = FakeMouse::new();
        let path = backup::ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let reads = m.calls();
        let mut backup = Some(path.to_string_lossy().into_owned());
        let mut gate = ready_gate();
        gate.set_pending(profile("Oyun", 500), 1);
        run_pending(&mut gate, &m, &mut backup, &t.0);
        // Yedek için 209/128/143 okumaları tekrarlanmadı. (208 okunur: `keys` boş profilde yuvanın
        // tuşları yedekteki özgün matrisle karşılaştırılır; fark yoksa hiçbir 80 gitmez.)
        let log = m.0.borrow().log.clone();
        assert!(log[reads..]
            .iter()
            .all(|(c, _)| ![209, 128, 143].contains(c)));
        assert!(m.0.borrow().key_writes.is_empty());
    }

    fn keys_profile(name: &str, codes: [[u8; 4]; 6]) -> Profile {
        Profile {
            keys: codes
                .iter()
                .map(|c| apex_proto::keys::code_to_hex(*c))
                .collect(),
            ..profile(name, 1000)
        }
    }

    #[test]
    fn run_pending_records_missing_slot_matrix_before_first_key_write() {
        let t = Tmp::new("rec208");
        let m = FakeMouse::new();
        let path = backup::ensure_in(&m, &None, &t.0).unwrap().unwrap();
        // Eski yedek: yuva 1 için 208 kaydı yok.
        let mut doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["fare"].as_object_mut().unwrap().remove("208_p1");
        std::fs::write(&path, doc.to_string()).unwrap();
        let mut backup = Some(path.to_string_lossy().into_owned());
        let mut codes = [[0u8; 4]; 6];
        codes.copy_from_slice(&default_matrix()[..6]);
        codes[3] = [1, 0, 0xF3, 0];
        let mut gate = ready_gate();
        gate.set_pending(keys_profile("Oyun", codes), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(matches!(step, Step::Applied { .. }), "{step:?}");
        assert_eq!(m.0.borrow().keys[1][3], [1, 0, 0xF3, 0]);
        // Yedeğe yazıldı ve ÖZGÜN (yazmadan önceki) matris.
        let orig = backup::original_keys(&path, 1).unwrap();
        assert_eq!(orig[3], [1, 0, 0xF4, 0]);
        // Tuşsuz sonraki profil, yuvayı yedekteki özgün matrise döndürür.
        gate.set_pending(profile("Başka", 1000), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(matches!(step, Step::Applied { .. }), "{step:?}");
        assert_eq!(m.0.borrow().keys[1], default_matrix());
    }

    #[test]
    fn keys_empty_profile_does_not_undo_changes_made_outside_apexpanel() {
        let t = Tmp::new("ext");
        let m = FakeMouse::new();
        let path = backup::ensure_in(&m, &None, &t.0).unwrap().unwrap();
        let mut backup = Some(path.to_string_lossy().into_owned());
        // Kullanıcı ApexPanel kapalıyken AJAZZ yazılımıyla yuva 1'in 3. girişini değiştirdi;
        // ApexPanel bu yuvaya hiç tuş yazmadı: tuşsuz profil bu değişikliği geri almamalı.
        m.0.borrow_mut().keys[1][3] = [1, 0, 0xF3, 0];
        let mut gate = ready_gate();
        gate.set_pending(profile("Başka", 1000), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(matches!(step, Step::Applied { .. }), "{step:?}");
        assert!(m.0.borrow().key_writes.is_empty());
        assert_eq!(m.0.borrow().keys[1][3], [1, 0, 0xF3, 0]);
    }

    #[test]
    fn invalid_profile_is_dropped_not_retried() {
        let t = Tmp::new("bad");
        let m = FakeMouse::new();
        let mut backup = None;
        let mut gate = ready_gate();
        let mut p = profile("Kötü", 500);
        p.dpi_stages.clear();
        gate.set_pending(p, 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(matches!(step, Step::Failed(_)), "{step:?}");
        assert!(gate.pending.is_none());
        assert!(m.sets().is_empty());
    }

    #[test]
    fn driver_appearing_after_backup_blocks_set_and_keeps_pending() {
        use std::rc::Rc;
        let t = Tmp::new("guard");
        let fake = Rc::new(FakeMouse::new());
        let running = Rc::new(std::cell::Cell::new(false));
        let r = running.clone();
        let link = GuardedLink::new(Box::new(fake.clone()), Box::new(move || r.get()));
        let mut gate = ready_gate();
        gate.set_pending(profile("Oyun", 500), 1);
        // Yedek alınırken sürücü yok; yedek bitince "açıldı" (yedek yalnızca okur).
        let p = backup::ensure_in(&link, &None, &t.0).unwrap().unwrap();
        let mut backup = Some(p.to_string_lossy().into_owned());
        running.set(true);
        let step = run_pending(&mut gate, &link, &mut backup, &t.0);
        assert_eq!(step, Step::Conflict);
        assert!(fake.sets().is_empty(), "sürücü açıkken hiç SET gitmemeli");
        assert!(gate.pending.is_some(), "profil bekletilir");
    }

    #[test]
    fn first_profile_only_when_slot_zero_is_active() {
        let t = Tmp::new("first");
        let m = FakeMouse::new();
        let mut backup = None;
        m.0.borrow_mut().active = 1;
        assert_eq!(first_profile(&m, &mut backup, &t.0), Ok(None));
        assert!(backup.is_some(), "yedek yine de alındı");
        m.0.borrow_mut().active = 0;
        let p = first_profile(&m, &mut backup, &t.0).unwrap().unwrap();
        assert_eq!(p.dpi_stages, vec![800, 1600, 3200]);
        assert!(m.sets().is_empty());

        // Gerçek AJ159 APEX seyrek 212 ([0, 800, 1000, 0, 0, 0, 0, 0], etkin 2) ilk çalıştırmada
        // hiç SET göndermeden olduğu gibi içe aktarılır; bozuk 212 ise Asleep değil Failed döner.
        let t2 = Tmp::new("first-sparse");
        let m2 = FakeMouse::new();
        m2.0.borrow_mut().o1[0] = reply_212(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
        let mut backup2 = None;
        let sparse = first_profile(&m2, &mut backup2, &t2.0).unwrap().unwrap();
        assert_eq!(sparse.dpi_stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(sparse.active_stage, 2);
        assert!(m2.sets().is_empty());

        m2.0.borrow_mut().o1[0] = reply_212(&[0, 800, 1000, 0, 0, 0, 0, 0], 0);
        assert!(matches!(
            mouse::read_profile(&m2),
            Err(MouseError::Failed(_))
        ));

        // Etkin donanım yuvası 0 dışında (ör. yuva 1) iken elle `read_profile` hiçbir SET
        // göndermeden o yuvanın seyrek 212 ayarlarını okur; boş profilli ve fare uykudayken
        // stand ekranı işi (`ScreenCtl` + `job_frames`) fareye hiç dokunmadan çalışır.
        let m3 = FakeMouse::new();
        m3.0.borrow_mut().active = 1;
        let mut s1 = reply_212(&[0, 800, 1000, 0, 0, 0, 0, 0], 2);
        s1[1] = 1;
        apex_proto::apply_checksum(&mut apex_proto::Packet(s1), apex_proto::ChecksumPos::Bit7, apex_proto::ChecksumAlgo::InvertedSum);
        m3.0.borrow_mut().o1[1] = s1;
        let (p_slot1, _, _) = mouse::read_profile(&m3).unwrap();
        assert_eq!(p_slot1.dpi_stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(p_slot1.active_stage, 2);
        assert!(m3.sets().is_empty(), "okuma sırasında yuva değiştirilmemeli");

        m3.set_asleep(true);
        let calls_before = m3.calls();
        let t_scr = Tmp::new("screen-only-sparse");
        let mut sctl = crate::screen_store::ScreenCtl::new(
            t_scr.0.clone(),
            crate::screen_store::Now::read(),
        );
        let mut scfg = crate::config::ScreenCfg::default();
        scfg.designs.push(apex_screen::Design {
            name: "Resim".into(),
            ..apex_screen::Design::default()
        });
        let out = sctl
            .send_design(&scfg, "Resim", 0, true, true, "", crate::screen_store::Now::read())
            .unwrap();
        let crate::screen_store::Outcome::Upload(job, _) = out else {
            panic!("expected upload job");
        };
        let (layer, frames) = job_frames(job).unwrap();
        assert_eq!((layer, frames.len()), (0, 1));
        assert_eq!(m3.calls(), calls_before, "ekran akışı uyuyan fareye dokunmamalı");
        assert!(m3.sets().is_empty());

        crate::i18n::with_locale(crate::i18n::Locale::ZhCn, || {
            assert_eq!(MouseError::Asleep.to_string(), "鼠标处于休眠状态或超出信号范围");
            assert_eq!(screen::UploadError::NotDongle.to_string(), "仅通过无线接收底座连接时才可更新底座屏幕");
        });
        crate::i18n::with_locale(crate::i18n::Locale::En, || {
            assert_eq!(MouseError::Driver.to_string(), "Official AJAZZ driver is open");
            assert_eq!(mouse::wired_write_msg(), "Writing settings over wired connection is pending verification");
        });
    }

    #[test]
    fn wired_link_never_writes_and_reports_readonly() {
        let t = Tmp::new("wired");
        let m = mouse::fake::ReadOnlyFake(FakeMouse::new());
        let mut backup = None;
        let mut gate = ready_gate();
        gate.set_pending(profile("Oyun", 500), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert_eq!(step, Step::ReadOnly);
        assert_eq!(
            m.0.calls(),
            0,
            "kablolu bağlantıya hiç dokunulmadı (yedek dahil)"
        );
        assert!(gate.pending.is_none(), "profil atıldı, yeniden denenmez");
        assert!(mouse::WIRED_WRITE_MSG.contains("Kablolu bağlantıda ayar yazma henüz doğrulanmadı"));
    }

    #[test]
    fn wired_write_goes_through_same_gates() {
        let wired = |write: bool| mouse::fake::WiredFake {
            mouse: std::rc::Rc::new(FakeMouse::new()),
            write,
        };

        // Bayrak kapalı: kablolu bağlantıya hiç SET gitmez (yedek bile alınmaz).
        let t = Tmp::new("wired-off");
        let m = wired(false);
        let (mut backup, mut gate) = (None, ready_gate());
        gate.set_pending(profile("Oyun", 250), 1);
        assert_eq!(
            run_pending(&mut gate, &m, &mut backup, &t.0),
            Step::ReadOnly
        );
        assert_eq!(m.mouse.calls(), 0);

        // Bayrak açık: önce yedek, sonra SET'ler, en son geri okuma.
        let t = Tmp::new("wired-on");
        let m = wired(true);
        let (mut backup, mut gate) = (None, ready_gate());
        gate.set_pending(profile("Oyun", 250), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &t.0);
        assert!(matches!(step, Step::Applied { .. }), "{step:?}");
        assert!(backup.as_ref().is_some_and(|p| Path::new(p).is_file()));
        let sets = m.mouse.sets();
        assert_eq!(sets[0], 5, "önce yuva değişir");
        assert!(sets.contains(&83) && sets.iter().all(|c| [5, 83, 84].contains(c)));
        assert_eq!(
            m.mouse.0.borrow().o0[1][9],
            apex_proto::rate_code(250).unwrap()
        );
        let log = m.mouse.0.borrow().log.clone();
        let last_set = log.iter().rposition(|(c, _)| c & 0x80 == 0).unwrap();
        assert!(last_set + 1 < log.len(), "son SET'ten sonra geri okuma var");

        // Orijinal sürücü çalışıyorsa bayrak açık olsa da hiçbir SET gitmez.
        let t = Tmp::new("wired-driver");
        let m = std::rc::Rc::new(wired(true));
        let g = GuardedLink::new(Box::new(m.clone()), Box::new(|| true));
        let (mut backup, mut gate) = (None, ready_gate());
        gate.set_pending(profile("Oyun", 250), 1);
        assert_eq!(
            run_pending(&mut gate, &g, &mut backup, &t.0),
            Step::Conflict
        );
        assert!(m.mouse.sets().is_empty());
        assert!(gate.pending.is_some(), "profil korunur");

        // Yedek alınamazsa (klasör yok) SET gitmez.
        let t = Tmp::new("wired-nobackup");
        let file = t.0.join("dosya");
        std::fs::write(&file, "x").unwrap();
        let m = wired(true);
        let (mut backup, mut gate) = (None, ready_gate());
        gate.set_pending(profile("Oyun", 250), 1);
        let step = run_pending(&mut gate, &m, &mut backup, &file.join("alt"));
        assert!(matches!(step, Step::BackupFailed(_)), "{step:?}");
        assert!(m.mouse.sets().is_empty());
    }

    #[test]
    fn wired_never_writes_key_matrix_even_with_wired_write() {
        use apex_proto::keys::code_to_hex;
        let t = Tmp::new("wired-keys");
        let m = mouse::fake::WiredFake {
            mouse: std::rc::Rc::new(FakeMouse::new()),
            write: true,
        };
        let mut p = profile("Oyun", 250);
        let mut codes = mouse::fake::default_matrix();
        codes[3] = [1, 0, 0xF3, 0];
        p.keys = codes[..6].iter().map(|c| code_to_hex(*c)).collect();
        let (mut backup, mut gate) = (None, ready_gate());
        gate.set_pending(p, 1);
        // Ayarlar yazılır, tuşlar uyarıyla atlanır: 80 hiç gönderilmez.
        match run_pending(&mut gate, &m, &mut backup, &t.0) {
            Step::Applied { warnings, .. } => {
                assert!(
                    warnings.iter().any(|w| w.contains(mouse::WIRED_KEYS_MSG)),
                    "{warnings:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(!m.mouse.sets().contains(&80));
        assert!(m.mouse.0.borrow().key_writes.is_empty());
        // Yedekten geri yükleme de kabloluda tuşlara dokunmaz.
        m.mouse.0.borrow_mut().keys[0][3] = [1, 0, 0xF3, 0];
        let path = PathBuf::from(backup.unwrap());
        let warnings = backup::restore_from(&m, &path).unwrap();
        assert!(warnings.iter().any(|w| w.contains(mouse::WIRED_KEYS_MSG)));
        assert!(!m.mouse.sets().contains(&80));
        // Doğrudan çağrı da reddedilir.
        let want: [[u8; 4]; 6] = codes[..6].try_into().unwrap();
        assert!(keys::apply_keys(
            &m,
            0,
            &want,
            Duration::ZERO,
            &mut |_, _| Ok(()),
            keys::KeyMode::Apply
        )
        .is_err());
        assert!(!m.mouse.sets().contains(&80));
    }

    #[test]
    fn shutdown_waits_for_worker_ack_and_returns_true_when_worker_gone() {
        let (tx, rx) = mpsc::channel::<DeviceCmd>();
        let h = std::thread::spawn(move || {
            if let Ok(DeviceCmd::Shutdown(d)) = rx.recv() {
                std::thread::sleep(Duration::from_millis(100));
                let _ = d.send(());
            }
        });
        let t0 = Instant::now();
        assert!(shutdown(&tx, Duration::from_secs(5)));
        assert!(t0.elapsed() >= Duration::from_millis(90), "işçiyi bekledi");
        h.join().unwrap();
        // İşçi yok: hemen true.
        assert!(shutdown(&tx, Duration::from_secs(5)));
        // İşçi cevap vermezse zaman aşımı: false.
        let (tx2, _rx2) = mpsc::channel::<DeviceCmd>();
        assert!(!shutdown(&tx2, Duration::from_millis(50)));
        SHUTTING_DOWN.store(false, Ordering::SeqCst);
    }
}
