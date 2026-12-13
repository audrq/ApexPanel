//! Güvenli feature report alışverişi.

use apex_proto::{check, Packet, SafetyError, SafetyMode};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Bir alışverişin (gönder + bekle + oku) toplam üst sınırı.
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
        self.0.lock().unwrap().send_feature_report(report)?;
        Ok(())
    }
    fn recv(&self, buf: &mut [u8]) -> Result<usize, HidError> {
        Ok(self.0.lock().unwrap().get_feature_report(buf)?)
    }
}

/// Salt-okuma feature report taşıyıcısı.
///
/// hidapi çağrıları Windows'ta zaman aşımsız bloke olabilir; bu yüzden her alışveriş
/// bir işçi iş parçacığında koşar ve çağıran en çok `EXCHANGE_TIMEOUT` bekler. Zaman
/// aşımında işçi sızdırılabilir (takılı kalan çağrı sonlandırılamaz) ve taşıyıcı
/// bozulmuş sayılır: sonraki çağrılar aygıta dokunmadan hemen `Timeout` döner.
pub struct Transport {
    io: Arc<dyn FeatureIo>,
    poisoned: AtomicBool,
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
            poisoned: AtomicBool::new(false),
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
        if self.poisoned.load(Ordering::SeqCst) {
            return Err(HidError::Timeout);
        }
        let report = p.to_report();
        let io = Arc::clone(&self.io);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("apex-hid-exchange".into())
            .spawn(move || {
                let r = (|| {
                    io.send(&report)?;
                    std::thread::sleep(delay);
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
        match rx.recv_timeout(EXCHANGE_TIMEOUT) {
            Ok(r) => r,
            Err(_) => {
                self.poisoned.store(true, Ordering::SeqCst);
                Err(HidError::Timeout)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_proto::{Packet, SafetyError, SafetyMode};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Fake {
        sends: AtomicUsize,
        recvs: AtomicUsize,
        sleep: Duration,
    }

    impl FeatureIo for Fake {
        fn send(&self, b: &[u8]) -> Result<(), HidError> {
            self.sends.fetch_add(1, Ordering::SeqCst);
            assert_eq!(b.len(), 65);
            assert_eq!(b[0], 0);
            Ok(())
        }
        fn recv(&self, b: &mut [u8]) -> Result<usize, HidError> {
            self.recvs.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.sleep);
            b[0] = 0;
            for (i, x) in b.iter_mut().enumerate().skip(1) {
                *x = i as u8;
            }
            Ok(b.len())
        }
    }

    fn transport(fake: Arc<Fake>) -> Transport {
        Transport::with_io(fake)
    }

    #[test]
    fn blocked_and_set_commands_never_touch_io() {
        let fake = Arc::new(Fake::default());
        let t = transport(fake.clone());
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
        let t = transport(fake.clone());
        let out = t
            .exchange(
                &Packet::new(0x8F),
                SafetyMode::ReadOnly,
                Duration::from_millis(1),
            )
            .unwrap();
        assert_eq!(out.len(), 64);
        assert_eq!(out[0], 1);
        assert_eq!(out[63], 64);
        assert_eq!(fake.sends.load(Ordering::SeqCst), 1);
        assert_eq!(fake.recvs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn slow_device_times_out_and_poisons_transport() {
        let fake = Arc::new(Fake {
            sleep: Duration::from_millis(1500),
            ..Default::default()
        });
        let t = transport(fake.clone());
        let start = Instant::now();
        let r = t.exchange(&Packet::new(0x8F), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Timeout)));
        assert!(start.elapsed() < Duration::from_millis(1300));
        // Sonraki çağrı hemen başarısız olmalı, aygıta dokunmamalı.
        let start = Instant::now();
        let r = t.exchange(&Packet::new(0x8F), SafetyMode::ReadOnly, Duration::ZERO);
        assert!(matches!(r, Err(HidError::Timeout)));
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(fake.sends.load(Ordering::SeqCst), 1);
    }
}
