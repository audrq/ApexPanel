//! Güvenli feature report alışverişi.

use apex_proto::cmd::{RELAY_READ, RELAY_STATUS};
use apex_proto::screen::{CLOCK_CMD, DATA_CMD, PREPARE_CMD};
use apex_proto::{check_erase, check_packet, relay_ready, Packet, SafetyError, SafetyMode};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Aygıt G/Ç'si için tanınan süre. Çağıran, istenen `delay` üstüne bunu bekler
/// (toplam bütçe `delay + EXCHANGE_TIMEOUT`); böylece 500 ms'lik bir gecikme tek başına
/// zaman aşımı üretmez.
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(1);

/// Röle hazır sorgusu aralığı (gözlenen hazır olma süresi 0,1-0,4 sn).
const RELAY_POLL_INTERVAL: Duration = Duration::from_millis(60);
/// Röle akışının toplam bekleme bütçesi (boşaltma dahil). Bütçe dolunca yeni yoklama
/// başlatılmaz; son yoklama ve FC okuması için pay bırakıldığından toplam süre 1 sn'nin altında kalır.
pub const RELAY_BUDGET: Duration = Duration::from_millis(900);
/// Röle adımlarında gönder ile oku arasındaki bekleme.
const RELAY_STEP_DELAY: Duration = Duration::from_millis(10);

#[derive(Debug)]
pub enum HidError {
    OriginalDriverRunning,
    /// Güvenlik süzgeci reddetti; aygıta hiçbir şey gönderilmedi.
    Blocked(SafetyError),
    Timeout,
    /// Röle zamanında hazır olmadı (fare uykuda/kapsam dışı olabilir); aygıt G/Ç'si sağlam,
    /// taşıyıcı bozulmadı, yeniden açmaya gerek yok.
    NotReady,
    /// Fare cevabının ilk baytı istek komutu değil; ham 64 bayt cevapla birlikte.
    /// Bazı komutlar (208 MOUSE_GET_KEYMATRIX, 209 MOUSE_GET_FNMATRIX) komut yankısı OLMADAN,
    /// veriyi bayt 0'dan başlatarak cevap verir; çağıran `raw`ı kendisi yorumlayabilir.
    InvalidResponse {
        expected: u8,
        got: u8,
        raw: Box<[u8; 64]>,
    },
    Hid(String),
    NotFound,
}

impl fmt::Display for HidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HidError::OriginalDriverRunning => write!(
                f,
                "orijinal AJAZZ sürücüsü çalışıyor; önce kapatın (aygıt açılmadı)"
            ),
            HidError::Blocked(e) => write!(f, "güvenlik süzgeci reddetti: {e}"),
            HidError::Timeout => write!(
                f,
                "aygıt 1 sn içinde cevap vermedi (fare kapalı/uykuda olabilir)"
            ),
            HidError::NotReady => write!(
                f,
                "fare cevap vermedi (röle hazır olmadı; fare uykuda ya da menzil dışında olabilir)"
            ),
            HidError::InvalidResponse { expected, got, .. } => write!(
                f,
                "fare cevabı komut yankısı taşımıyor: beklenen {expected:02X}, gelen {got:02X}"
            ),
            HidError::Hid(m) => write!(f, "HID hatası: {m}"),
            HidError::NotFound => write!(f, "aygıt bulunamadı"),
        }
    }
}

impl std::error::Error for HidError {}

impl From<SafetyError> for HidError {
    fn from(e: SafetyError) -> Self {
        HidError::Blocked(e)
    }
}

impl From<hidapi::HidError> for HidError {
    fn from(e: hidapi::HidError) -> Self {
        HidError::Hid(e.to_string())
    }
}

/// Feature report G/Ç soyutlaması (gerçek aygıt ya da test sahtesi).
pub trait FeatureIo: Send + Sync {
    fn send(&self, report: &[u8]) -> Result<(), HidError>;
    fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError>;
}

struct HidIo(Mutex<hidapi::HidDevice>);

impl FeatureIo for HidIo {
    fn send(&self, report: &[u8]) -> Result<(), HidError> {
        lock_dev(&self.0)?.send_feature_report(report)?;
        Ok(())
    }
    fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError> {
        Ok(lock_dev(&self.0)?.get_feature_report(buf)?)
    }
}

fn lock_dev(
    m: &Mutex<hidapi::HidDevice>,
) -> Result<std::sync::MutexGuard<'_, hidapi::HidDevice>, HidError> {
    m.lock()
        .map_err(|_| HidError::Hid("aygıt kilidi bozuldu".into()))
}

/// Salt-okuma feature report taşıyıcısı.
///
/// hidapi çağrıları Windows'ta zaman aşımsız bloke olabilir; bu yüzden her alışveriş
/// bir işçi iş parçacığında koşar ve çağıran en çok `delay + EXCHANGE_TIMEOUT` bekler.
/// Alışverişler birbirine karışmaz: tek bir kilit gönder, bekle, oku boyunca tutulur.
/// Zaman aşımında işçi sızdırılabilir (takılı kalan çağrı sonlandırılamaz) ve taşıyıcı
/// bozulmuş sayılır: sonraki çağrılar aygıta dokunmadan hemen `Timeout` döner.
pub struct Transport {
    io: Arc<dyn FeatureIo>,
    /// Alışverişleri sıraya dizer (komut/cevap iç içe geçmesin).
    lock: Mutex<()>,
    poisoned: Arc<AtomicBool>,
}

impl Transport {
    /// Orijinal sürücü korumasından geçip aygıtı açar; sürücü çalışıyorsa hiçbir şey açılmaz.
    pub fn open(info: &crate::DeviceInfo) -> Result<Transport, HidError> {
        if crate::guard::original_driver_running() {
            return Err(HidError::OriginalDriverRunning);
        }
        let api = hidapi::HidApi::new()?;
        // Yol yeniden doğrulanır: yalnızca aynı türde sınıflanan bir komut arayüzü açılır.
        let known = api.device_list().any(|d| {
            d.path().to_string_lossy() == info.path
                && crate::device::classify(d.vendor_id(), d.product_id(), d.usage_page(), d.usage())
                    == Some(info.kind)
        });
        if !known {
            return Err(HidError::NotFound);
        }
        let path = std::ffi::CString::new(info.path.as_str())
            .map_err(|_| HidError::Hid("geçersiz aygıt yolu".into()))?;
        let dev = api.open_path(&path)?;
        Ok(Transport::with_io(Arc::new(HidIo(Mutex::new(dev)))))
    }

    /// Verilen G/Ç ile taşıyıcı kurar (koruma yok; yalnızca crate içi ve testler için).
    pub(crate) fn with_io(io: Arc<dyn FeatureIo>) -> Transport {
        Transport {
            io,
            lock: Mutex::new(()),
            poisoned: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Önce güvenlik süzgeci (G/Ç'den ÖNCE), sonra gönder, `delay` bekle, 65 bayt oku;
    /// rapor kimliği baytı atılarak 64 bayt döner.
    pub fn exchange(
        &self,
        p: &Packet,
        mode: SafetyMode,
        delay: Duration,
    ) -> Result<[u8; 64], HidError> {
        check_packet(p, mode)?;
        // Kilit, başka bir çağıranın zaman aşımı bayrağını görebilmemiz için bayraktan önce alınır.
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.exchange_locked(p, delay)
    }

    /// Ekran belleğini silen 172 paketi (yalnızca `check_erase`ten geçen) ALICIYA gönderilir,
    /// `delay` sonra cevap okunur. Çağıran taşıyıcının alıcı olduğunu bilmelidir.
    pub fn erase_screen(
        &self,
        p: &Packet,
        mode: SafetyMode,
        delay: Duration,
    ) -> Result<[u8; 64], HidError> {
        check_erase(p, mode)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.exchange_locked(p, delay)
    }

    /// `exchange` gibi süzgeç, kilit ve zaman aşımıyla gönderir; cevap OKUMAZ (ekran verisi ve
    /// saat paketleri). Zaman aşımında taşıyıcı bozulmuş sayılır.
    pub fn send_only(&self, p: &Packet, mode: SafetyMode) -> Result<(), HidError> {
        check_packet(p, mode)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let report = p.to_report();
        self.on_worker(EXCHANGE_TIMEOUT, move |io, _| io.send(&report))
    }

    /// Fareyle alıcı üzerinden (röle) konuşur; bütün akış tek kilit altında koşar.
    /// Güvenlik süzgeci G/Ç'den ÖNCE çalışır. Akış: (önceki çağrıdan kalmış hazır cevap varsa
    /// boşalt), `p` gönder (bayat cevap yok sayılır), bir yoklama aralığı bekle, `RELAY_STATUS`
    /// (sağlamasız) biçimi doğru ve hazır (`relay_ready`) olana kadar yokla, `RELAY_READ`
    /// (sağlamasız) ile fare cevabını al. Toplam bekleme `RELAY_BUDGET` ile sınırlı; hazır
    /// olmazsa `NotReady` (taşıyıcı bozulmaz); aygıt G/Ç'si takılırsa `Timeout`.
    ///
    /// Cevabın ilk baytı `p.cmd()` değilse `InvalidResponse` döner ve ham cevabı taşır. Gerçek
    /// cihazda 208 (MOUSE_GET_KEYMATRIX) ve 209 (MOUSE_GET_FNMATRIX) komut yankısı olmadan,
    /// veriyi bayt 0'dan başlatarak cevap verir (`01 00 F0 00 ...`); bu yüzden onlar hep bu
    /// hatayla döner ve veri `raw` içindedir.
    pub fn exchange_mouse(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
        self.exchange_mouse_with(p, mode, RELAY_POLL_INTERVAL, RELAY_BUDGET)
    }

    fn exchange_mouse_with(
        &self,
        p: &Packet,
        mode: SafetyMode,
        poll: Duration,
        budget: Duration,
    ) -> Result<[u8; 64], HidError> {
        // Ekran/saat komutları alıcının kendisine gider; fareye röleyle asla gönderilmez.
        if matches!(p.cmd(), PREPARE_CMD | DATA_CMD | CLOCK_CMD) {
            return Err(HidError::Blocked(SafetyError::NotAllowedWrite(p.cmd())));
        }
        check_packet(p, mode)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let start = Instant::now();
        let status = Packet::new(RELAY_STATUS);
        let read = Packet::new(RELAY_READ);
        // Önceki çağrı hazır olmadan vazgeçtiyse cevap sonradan gelip okunmadan kalmış olabilir;
        // yeni cevapla karışmasın diye boşalt.
        if relay_ready(&self.exchange_locked(&status, RELAY_STEP_DELAY)?) {
            self.exchange_locked(&read, RELAY_STEP_DELAY)?;
        }
        self.exchange_locked(p, RELAY_STEP_DELAY)?;
        loop {
            if start.elapsed() + poll > budget {
                return Err(HidError::NotReady);
            }
            std::thread::sleep(poll);
            if relay_ready(&self.exchange_locked(&status, RELAY_STEP_DELAY)?) {
                break;
            }
        }
        let r = self.exchange_locked(&read, RELAY_STEP_DELAY)?;
        if r[0] != p.cmd() {
            return Err(HidError::InvalidResponse {
                expected: p.cmd(),
                got: r[0],
                raw: Box::new(r),
            });
        }
        Ok(r)
    }

    /// Kilit çağıranda tutulur; güvenlik denetimi çağıranın işidir.
    fn exchange_locked(&self, p: &Packet, delay: Duration) -> Result<[u8; 64], HidError> {
        let report = p.to_report();
        self.on_worker(delay + EXCHANGE_TIMEOUT, move |io, poisoned| {
            io.send(&report)?;
            // Çağıran vazgeçtiyse aygıttan cevap okumaya kalkma.
            if poisoned.load(Ordering::SeqCst) {
                return Err(HidError::Timeout);
            }
            std::thread::sleep(delay);
            if poisoned.load(Ordering::SeqCst) {
                return Err(HidError::Timeout);
            }
            let mut buf = [0u8; 65];
            let n = io.recv(&mut buf)?;
            if n < 65 {
                return Err(HidError::Hid(format!("kısa cevap: {n} bayt")));
            }
            let mut out = [0u8; 64];
            out.copy_from_slice(&buf[1..]);
            Ok(out)
        })
    }

    /// G/Ç'yi işçi iş parçacığında koşturur ve en çok `budget` bekler; aşılırsa taşıyıcı bozulur.
    fn on_worker<T: Send + 'static>(
        &self,
        budget: Duration,
        job: impl FnOnce(&dyn FeatureIo, &AtomicBool) -> Result<T, HidError> + Send + 'static,
    ) -> Result<T, HidError> {
        if self.poisoned.load(Ordering::SeqCst) {
            return Err(HidError::Timeout);
        }
        let io = Arc::clone(&self.io);
        let poisoned = Arc::clone(&self.poisoned);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("apex-hid-exchange".into())
            .spawn(move || {
                let _ = tx.send(job(io.as_ref(), &poisoned));
            })
            .map_err(|e| HidError::Hid(e.to_string()))?;
        match rx.recv_timeout(budget) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.poisoned.store(true, Ordering::SeqCst);
                Err(HidError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(HidError::Hid(
                "işçi iş parçacığı beklenmedik biçimde sonlandı".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_proto::{Packet, SafetyError, SafetyMode};
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    #[derive(Default)]
    struct Fake {
        sends: AtomicUsize,
        recvs: AtomicUsize,
        send_sleep: Duration,
        recv_sleep: Duration,
        short: AtomicBool,
        panic_recv: bool,
    }

    impl FeatureIo for Fake {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            self.sends.fetch_add(1, Ordering::SeqCst);
            assert_eq!(b.len(), 65);
            assert_eq!(b[0], 0);
            assert_eq!(&b[1..], &Packet::new(0x8F).0[..]);
            std::thread::sleep(self.send_sleep);
            Ok(())
        }
        fn recv(&self, b: &mut [u8]) -> Result<usize, HidError> {
            self.recvs.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic_recv, "sahte işçi çöktü");
            std::thread::sleep(self.recv_sleep);
            b[0] = 0;
            for (i, x) in b.iter_mut().enumerate().skip(1) {
                *x = i as u8;
            }
            Ok(if self.short.load(Ordering::SeqCst) {
                10
            } else {
                b.len()
            })
        }
    }

    fn get() -> Packet {
        Packet::new(0x8F)
    }

    #[test]
    fn blocked_and_set_commands_never_touch_io() {
        let fake = Arc::new(Fake::default());
        let t = Transport::with_io(fake.clone());
        let r = t.exchange(&Packet::new(44), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(
            r,
            Err(HidError::Blocked(SafetyError::Blocked(44)))
        ));
        let r = t.exchange(&Packet::new(83), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(
            r,
            Err(HidError::Blocked(SafetyError::NotARead(83)))
        ));
        assert_eq!(fake.sends.load(Ordering::SeqCst), 0);
        assert_eq!(fake.recvs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn valid_get_returns_payload_without_report_id() {
        let fake = Arc::new(Fake::default());
        let t = Transport::with_io(fake.clone());
        let out = t
            .exchange(&get(), SafetyMode::ReadOnly, Duration::from_millis(1))
            .unwrap();
        assert_eq!(out.len(), 64);
        assert_eq!(out[0], 1);
        assert_eq!(out[63], 64);
        assert_eq!(fake.sends.load(Ordering::SeqCst), 1);
        assert_eq!(fake.recvs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn delay_is_not_part_of_io_budget() {
        let t = Transport::with_io(Arc::new(Fake::default()));
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::from_millis(1100));
        assert!(r.is_ok());
    }

    #[test]
    fn slow_device_times_out_and_poisons_transport() {
        let fake = Arc::new(Fake {
            recv_sleep: Duration::from_millis(1500),
            ..Default::default()
        });
        let t = Transport::with_io(fake.clone());
        let start = Instant::now();
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Timeout)));
        assert!(start.elapsed() < Duration::from_millis(1300));
        // Sonraki çağrı hemen başarısız olmalı, aygıta dokunmamalı.
        let start = Instant::now();
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Timeout)));
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(fake.sends.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn worker_skips_recv_after_caller_gave_up() {
        let fake = Arc::new(Fake {
            send_sleep: Duration::from_millis(1200),
            ..Default::default()
        });
        let t = Transport::with_io(fake.clone());
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Timeout)));
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(fake.recvs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn short_response_is_hid_error_and_does_not_poison() {
        let fake = Arc::new(Fake::default());
        fake.short.store(true, Ordering::SeqCst);
        let t = Transport::with_io(fake.clone());
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Hid(_))));
        fake.short.store(false, Ordering::SeqCst);
        assert!(t
            .exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO)
            .is_ok());
    }

    #[test]
    fn panicking_worker_is_hid_error_not_timeout() {
        let fake = Arc::new(Fake {
            panic_recv: true,
            ..Default::default()
        });
        let t = Transport::with_io(fake);
        let r = t.exchange(&get(), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Hid(_))));
    }

    /// Röle sahtesi: son gönderilen komuta göre cevap verir.
    struct RelayFake {
        sent: Mutex<Vec<u8>>,
        /// Kaçıncı F7'de hazır olunur (1 tabanlı); 0 = hiç.
        ready_at: usize,
        status_calls: AtomicUsize,
        mouse_reply_cmd: u8,
    }

    impl RelayFake {
        fn new(ready_at: usize, mouse_reply_cmd: u8) -> Arc<RelayFake> {
            Arc::new(RelayFake {
                sent: Mutex::new(Vec::new()),
                ready_at,
                status_calls: AtomicUsize::new(0),
                mouse_reply_cmd,
            })
        }
        fn log(&self) -> Vec<u8> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl FeatureIo for RelayFake {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            self.sent.lock().unwrap().push(b[1]);
            // Röle komutları sağlamasız, fare komutu BIT7 sağlamalı olmalı.
            if b[1] == RELAY_STATUS || b[1] == RELAY_READ {
                assert!(b[2..].iter().all(|&x| x == 0));
            }
            Ok(())
        }
        fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError> {
            let last = *self.sent.lock().unwrap().last().unwrap();
            buf.fill(0);
            match last {
                RELAY_STATUS => {
                    let n = self.status_calls.fetch_add(1, Ordering::SeqCst) + 1;
                    buf[1] = u8::from(self.ready_at != 0 && n >= self.ready_at);
                    buf[3] = 0x58;
                }
                RELAY_READ => buf[1] = self.mouse_reply_cmd,
                _ => buf[1] = 0xEE, // bayat cevap
            }
            Ok(65)
        }
    }

    fn mouse_get() -> Packet {
        Packet::new(0xD4)
    }

    #[test]
    fn relay_happy_path() {
        // ready_at=4: ilk F7 (boşaltma yoklaması) sayılır, sonraki 3 yoklamada hazır olur.
        let fake = RelayFake::new(4, 0xD4);
        let t = Transport::with_io(fake.clone());
        let r = t
            .exchange_mouse_with(
                &mouse_get(),
                SafetyMode::ReadOnly,
                Duration::from_millis(1),
                RELAY_BUDGET,
            )
            .unwrap();
        assert_eq!(r[0], 0xD4);
        assert_eq!(
            fake.log(),
            vec![
                RELAY_STATUS,
                0xD4,
                RELAY_STATUS,
                RELAY_STATUS,
                RELAY_STATUS,
                RELAY_READ
            ]
        );
    }

    #[test]
    fn relay_never_ready_times_out_without_poisoning() {
        let fake = RelayFake::new(0, 0xD4);
        let t = Transport::with_io(fake.clone());
        let start = Instant::now();
        let r = t.exchange_mouse_with(
            &mouse_get(),
            SafetyMode::ReadOnly,
            Duration::from_millis(1),
            Duration::from_millis(60),
        );
        assert!(matches!(r, Err(HidError::NotReady)));
        assert!(start.elapsed() < Duration::from_millis(300));
        // Boşaltma yoklaması + en az bir bekleme yoklaması.
        assert!(fake.status_calls.load(Ordering::SeqCst) >= 2);
        assert!(!fake.log().contains(&RELAY_READ));
        // Taşıyıcı bozulmadı: sonraki çağrı yine aygıta gider.
        let before = fake.log().len();
        let _ = t.exchange_mouse_with(
            &mouse_get(),
            SafetyMode::ReadOnly,
            Duration::from_millis(1),
            Duration::from_millis(60),
        );
        assert!(fake.log().len() > before);
    }

    #[test]
    fn relay_budget_is_at_most_one_second() {
        assert!(RELAY_BUDGET <= Duration::from_secs(1));
        let fake = RelayFake::new(0, 0xD4);
        let t = Transport::with_io(fake);
        let start = Instant::now();
        let r = t.exchange_mouse(&mouse_get(), SafetyMode::ReadOnly);
        assert!(matches!(r, Err(HidError::NotReady)));
        assert!(
            start.elapsed() <= Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
    }

    /// F7'ye bayat bir 208 tamponuyla (`01 00 F0 00 ..`) cevap veren alıcı.
    struct StaleStatusRelay {
        sent: Mutex<Vec<u8>>,
    }

    impl FeatureIo for StaleStatusRelay {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            self.sent.lock().unwrap().push(b[1]);
            Ok(())
        }
        fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError> {
            buf.fill(0);
            buf[1..5].copy_from_slice(&[0x01, 0x00, 0xF0, 0x00]);
            Ok(65)
        }
    }

    #[test]
    fn stale_status_buffer_is_not_ready() {
        let fake = Arc::new(StaleStatusRelay {
            sent: Mutex::new(Vec::new()),
        });
        let t = Transport::with_io(fake.clone());
        let r = t.exchange_mouse_with(
            &mouse_get(),
            SafetyMode::ReadOnly,
            Duration::from_millis(1),
            Duration::from_millis(30),
        );
        assert!(matches!(r, Err(HidError::NotReady)));
        assert!(!fake.sent.lock().unwrap().contains(&RELAY_READ));
    }

    #[test]
    fn relay_wrong_reply_command_is_invalid_response() {
        let fake = RelayFake::new(1, 0xD3);
        let t = Transport::with_io(fake);
        let r = t.exchange_mouse_with(
            &mouse_get(),
            SafetyMode::ReadOnly,
            Duration::from_millis(1),
            RELAY_BUDGET,
        );
        match r {
            Err(HidError::InvalidResponse { expected, got, raw }) => {
                assert_eq!((expected, got, raw[0]), (0xD4, 0xD3, 0xD3));
            }
            other => panic!("beklenmeyen: {other:?}"),
        }
    }

    #[test]
    fn relay_blocked_command_never_touches_io() {
        let fake = RelayFake::new(1, 0xD4);
        let t = Transport::with_io(fake.clone());
        for c in [44u8, 83] {
            let r = t.exchange_mouse(&Packet::new(c), SafetyMode::ReadOnly);
            assert!(matches!(r, Err(HidError::Blocked(_))));
        }
        assert!(fake.log().is_empty());
    }

    /// Gönderileni ham olarak kaydeder; okuma sayılır.
    #[derive(Default)]
    struct Sink {
        sent: Mutex<Vec<Vec<u8>>>,
        recvs: AtomicUsize,
        send_sleep: Duration,
    }

    impl FeatureIo for Sink {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            self.sent.lock().unwrap().push(b.to_vec());
            std::thread::sleep(self.send_sleep);
            Ok(())
        }
        fn recv(&self, _: &mut [u8]) -> Result<usize, HidError> {
            self.recvs.fetch_add(1, Ordering::SeqCst);
            Ok(65)
        }
    }

    fn clock() -> Packet {
        apex_proto::screen::clock_packet(&apex_proto::screen::ClockTime {
            year: 2026,
            month: 12,
            day: 14,
            hour: 1,
            minute: 2,
            second: 3,
        })
        .unwrap()
    }

    #[test]
    fn send_only_sends_and_never_reads() {
        let fake = Arc::new(Sink::default());
        let t = Transport::with_io(fake.clone());
        t.send_only(&clock(), SafetyMode::Write).unwrap();
        assert_eq!(
            *fake.sent.lock().unwrap(),
            vec![clock().to_report().to_vec()]
        );
        assert_eq!(fake.recvs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn filter_runs_before_io_for_send_only_and_exchange() {
        let fake = Arc::new(Sink::default());
        let t = Transport::with_io(fake.clone());
        let mut bad = clock();
        bad.0[10] = 13; // sağlama da ay da bozuk
        for (p, mode) in [
            (bad, SafetyMode::Write),
            (clock(), SafetyMode::ReadOnly),
            (Packet::new(44), SafetyMode::Write),
            (Packet::new(37), SafetyMode::Write),
        ] {
            assert!(matches!(t.send_only(&p, mode), Err(HidError::Blocked(_))));
            assert!(matches!(
                t.exchange(&p, mode, Duration::ZERO),
                Err(HidError::Blocked(_))
            ));
        }
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn send_only_timeout_poisons_transport() {
        let fake = Arc::new(Sink {
            send_sleep: Duration::from_millis(1500),
            ..Default::default()
        });
        let t = Transport::with_io(fake.clone());
        let r = t.send_only(&clock(), SafetyMode::Write);
        assert!(matches!(r, Err(HidError::Timeout)));
        let start = Instant::now();
        let r = t.send_only(&clock(), SafetyMode::Write);
        assert!(matches!(r, Err(HidError::Timeout)));
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
    }

    /// Kalıcı cevaplı röle: fare komutu gelince cevap bekler; cevap okunana kadar kalır ve
    /// bekleyen cevap varken gelen yeni komut onu ezmez (gerçek yarış durumunu taklit eder).
    struct StickyRelay {
        answer: Mutex<Option<[u8; 64]>>,
        last: Mutex<u8>,
    }

    impl FeatureIo for StickyRelay {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            *self.last.lock().unwrap() = b[1];
            if b[1] != RELAY_STATUS && b[1] != RELAY_READ {
                let mut a = self.answer.lock().unwrap();
                if a.is_none() {
                    let mut r = [0u8; 64];
                    r[0] = b[1];
                    r[1] = b[2]; // profil
                    *a = Some(r);
                }
            }
            Ok(())
        }
        fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError> {
            buf.fill(0);
            let last = *self.last.lock().unwrap();
            let mut a = self.answer.lock().unwrap();
            match last {
                RELAY_STATUS => buf[1] = u8::from(a.is_some()),
                RELAY_READ => {
                    if let Some(r) = a.take() {
                        buf[1..].copy_from_slice(&r);
                    }
                }
                _ => {}
            }
            Ok(65)
        }
    }

    #[test]
    fn leftover_answer_is_drained_not_returned() {
        let mut stale = [0u8; 64];
        stale[0] = 0xD4;
        stale[1] = 0; // profil 0 cevabı, önceki çağrıdan kalmış
        let t = Transport::with_io(Arc::new(StickyRelay {
            answer: Mutex::new(Some(stale)),
            last: Mutex::new(0),
        }));
        let mut req = Packet::new(0xD4);
        req.0[1] = 1; // profil 1
        let r = t
            .exchange_mouse_with(
                &req,
                SafetyMode::ReadOnly,
                Duration::from_millis(1),
                RELAY_BUDGET,
            )
            .unwrap();
        assert_eq!((r[0], r[1]), (0xD4, 1));
    }
}
