//! DPI düğmesi bildirimi dinleyicisi: stand'ın MI_01 vendor giriş arayüzünü pasif dinler
//! (yalnızca okuma). Kendi iş parçacığında koşar; hata ya da çıkarılmada biter ve işçiye
//! `Rescan` yollar.

use crate::events::{AppEvent, EventSink};
use apex_hid::{VendorInput, VendorInputInfo};
use apex_proto::{decode_input_report, InputEvent};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Okuma zaman aşımı: durdurma bayrağı en geç bu sürede fark edilir (bırakma ≤ 5 sn için kısa).
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const PID_DONGLE: u16 = 0x5007;

/// Dinleyiciden işçiye haber bayrakları. İşçi kanalın göndericisini tutmaz (hub düşürünce
/// kapanabilsin); dinleyici bu bayrakları kurar, işçi her uyanışta okur.
#[derive(Default)]
pub struct Flags {
    /// DPI düğmesine basıldı: fare uyanık.
    pub seen: AtomicBool,
    /// Dinleyici hata/çıkarılma ile bitti: aygıt yeniden taransın.
    pub rescan: AtomicBool,
}

/// DPI bildirimini taşıyan arayüz: stand (PID 0x5007), MI_01, vendor sayfası 0xFFFF, usage 1.
pub fn is_dpi_interface(i: &VendorInputInfo) -> bool {
    i.pid == PID_DONGLE && i.interface_number == 1 && i.usage_page == 0xFFFF && i.usage == 1
}

pub fn spawn(
    info: VendorInputInfo,
    stop: Arc<AtomicBool>,
    sink: EventSink,
    flags: Arc<Flags>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("apexpanel-dpi".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let Ok(input) = VendorInput::open(&info) else {
                if !stop.load(Ordering::SeqCst) {
                    flags.rescan.store(true, Ordering::SeqCst);
                }
                return;
            };
            while !stop.load(Ordering::SeqCst) {
                match input.read_input(READ_TIMEOUT) {
                    Ok(Some(d)) => {
                        if let Some(InputEvent::DpiStage(i)) = decode_input_report(&d) {
                            sink.send(AppEvent::DpiStage(i));
                            // DPI düğmesine basıldıysa fare uyanıktır.
                            flags.seen.store(true, Ordering::SeqCst);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {
                        if !stop.load(Ordering::SeqCst) {
                            flags.rescan.store(true, Ordering::SeqCst);
                        }
                        break;
                    }
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(pid: u16, iface: i32, page: u16, usage: u16) -> VendorInputInfo {
        VendorInputInfo {
            path: String::new(),
            pid,
            usage_page: page,
            usage,
            interface_number: iface,
            product: String::new(),
        }
    }

    #[test]
    fn picks_only_mi01_vendor_usage1_of_dongle() {
        assert!(is_dpi_interface(&info(0x5007, 1, 0xFFFF, 1)));
        assert!(!is_dpi_interface(&info(0x5007, 0, 0xFFFF, 1)));
        assert!(!is_dpi_interface(&info(0x5007, 1, 0xFF00, 1)));
        assert!(!is_dpi_interface(&info(0x5007, 1, 0xFFFF, 2)));
        assert!(!is_dpi_interface(&info(0x4026, 1, 0xFFFF, 1)));
    }
}
