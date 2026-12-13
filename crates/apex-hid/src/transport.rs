//! Güvenli feature report alışverişi.

use apex_proto::cmd::{RELAY_READ, RELAY_STATUS};
use apex_proto::{check, Packet, SafetyError, SafetyMode};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Aygıt G/Ç'si için tanınan süre. Çağıran, istenen `delay` üstüne bunu bekler
/// (toplam bütçe `delay + EXCHANGE_TIMEOUT`); böylece 500 ms'lik bir gecikme tek başına
/// zaman aşımı üretmez.
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(1);

/// Röle hazır sorgusu aralığı ve en çok deneme sayısı (gözlenen hazır olma süresi 0,1-0,4 sn).
const RELAY_POLL_INTERVAL: Duration = Duration::from_millis(60);
const RELAY_MAX_POLLS: usize = 20;
/// Röle adımlarında gönder ile oku arasındaki bekleme.
const RELAY_STEP_DELAY: Duration = Duration::from_millis(10);

#[derive(Debug)]
pub enum HidError {
    OriginalDriverRunning,
    /// Güvenlik süzgeci reddetti; aygıta hiçbir şey gönderilmedi.
    Blocked(SafetyError),
    Timeout,
    /// Röle fareden komuta uygun cevap getirmedi (cevabın komut baytı farklı).
    InvalidResponse {
        expected: u8,
        got: u8,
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
            HidError::InvalidResponse { expected, got } => write!(
                f,
                "fare cevabı geçersiz: beklenen komut {expected:02X}, gelen {got:02X}"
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
        let path = std::ffi::CString::new(info.path.as_str())
            .map_err(|_| HidError::Hid("geçersiz aygıt yolu".into()))?;
        let dev = api.open_path(&path)?;
        Ok(Transport::with_io(Arc::new(HidIo(Mutex::new(dev)))))
    }

    /// Verilen G/Ç ile taşıyıcı kurar (koruma yok; test ve sahte aygıtlar için).
    pub fn with_io(io: Arc<dyn FeatureIo>) -> Transport {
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
        check(p.cmd(), mode)?;
        // Kilit, başka bir çağıranın zaman aşımı bayrağını görebilmemiz için bayraktan önce alınır.
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.exchange_locked(p, delay)
    }

    /// Fareyle alıcı üzerinden (röle) konuşur; bütün akış tek kilit altında koşar.
    /// Güvenlik süzgeci G/Ç'den ÖNCE çalışır. Akış: `p` gönder (bayat cevap yok sayılır),
    /// `RELAY_STATUS` (sağlamasız) cevap[0]==1 olana kadar yokla, `RELAY_READ` (sağlamasız) ile
    /// fare cevabını al. Hazır olmazsa `Timeout` (taşıyıcı bozulmaz), cevabın komut baytı
    /// `p.cmd()` değilse `InvalidResponse`.
    pub fn exchange_mouse(&self, p: &Packet, mode: SafetyMode) -> Result<[u8; 64], HidError> {
        self.exchange_mouse_with(p, mode, RELAY_POLL_INTERVAL)
    }

    fn exchange_mouse_with(
        &self,
        p: &Packet,
        mode: SafetyMode,
        poll: Duration,
    ) -> Result<[u8; 64], HidError> {
        check(p.cmd(), mode)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.exchange_locked(p, RELAY_STEP_DELAY)?;
        let status = Packet::new(RELAY_STATUS);
        let mut ready = false;
        for i in 0..RELAY_MAX_POLLS {
            if i > 0 {
                std::thread::sleep(poll);
            }
            if self.exchange_locked(&status, RELAY_STEP_DELAY)?[0] == 1 {
                ready = true;
                break;
            }
        }
        if !ready {
            return Err(HidError::Timeout);
        }
        let r = self.exchange_locked(&Packet::new(RELAY_READ), RELAY_STEP_DELAY)?;
        if r[0] != p.cmd() {
            return Err(HidError::InvalidResponse {
                expected: p.cmd(),
                got: r[0],
            });
        }
        Ok(r)
    }

    /// Kilit çağıranda tutulur; güvenlik denetimi çağıranın işidir.
    fn exchange_locked(&self, p: &Packet, delay: Duration) -> Result<[u8; 64], HidError> {
        if self.poisoned.load(Ordering::SeqCst) {
            return Err(HidError::Timeout);
        }
        let report = p.to_report();
        let io = Arc::clone(&self.io);
        let poisoned = Arc::clone(&self.poisoned);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("apex-hid-exchange".into())
            .spawn(move || {
                let r = (|| {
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
                })();
                let _ = tx.send(r);
            })
            .map_err(|e| HidError::Hid(e.to_string()))?;
        match rx.recv_timeout(delay + EXCHANGE_TIMEOUT) {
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
        let fake = RelayFake::new(3, 0xD4);
        let t = Transport::with_io(fake.clone());
        let r = t
            .exchange_mouse_with(&mouse_get(), SafetyMode::ReadOnly, Duration::from_millis(1))
            .unwrap();
        assert_eq!(r[0], 0xD4);
        assert_eq!(
            fake.log(),
            vec![0xD4, RELAY_STATUS, RELAY_STATUS, RELAY_STATUS, RELAY_READ]
        );
    }

    #[test]
    fn relay_never_ready_times_out_without_poisoning() {
        let fake = RelayFake::new(0, 0xD4);
        let t = Transport::with_io(fake.clone());
        let r = t.exchange_mouse_with(&mouse_get(), SafetyMode::ReadOnly, Duration::from_millis(1));
        assert!(matches!(r, Err(HidError::Timeout)));
        assert_eq!(fake.status_calls.load(Ordering::SeqCst), RELAY_MAX_POLLS);
        assert!(!fake.log().contains(&RELAY_READ));
        // Taşıyıcı bozulmadı: sonraki çağrı yine aygıta gider.
        let before = fake.log().len();
        let _ = t.exchange_mouse_with(&mouse_get(), SafetyMode::ReadOnly, Duration::from_millis(1));
        assert!(fake.log().len() > before);
    }

    #[test]
    fn relay_wrong_reply_command_is_invalid_response() {
        let fake = RelayFake::new(1, 0xD3);
        let t = Transport::with_io(fake);
        let r = t.exchange_mouse_with(&mouse_get(), SafetyMode::ReadOnly, Duration::from_millis(1));
        assert!(matches!(
            r,
            Err(HidError::InvalidResponse {
                expected: 0xD4,
                got: 0xD3
            })
        ));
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
}
