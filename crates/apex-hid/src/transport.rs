//! Güvenli feature report alışverişi.

use apex_proto::{check, Packet, SafetyError, SafetyMode};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Aygıt G/Ç'si için tanınan süre. Çağıran, istenen `delay` üstüne bunu bekler
/// (toplam bütçe `delay + EXCHANGE_TIMEOUT`); böylece 500 ms'lik bir gecikme tek başına
/// zaman aşımı üretmez.
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum HidError {
    OriginalDriverRunning,
    /// Güvenlik süzgeci reddetti; aygıta hiçbir şey gönderilmedi.
    Blocked(SafetyError),
    Timeout,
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
}
