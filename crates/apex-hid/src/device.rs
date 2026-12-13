//! Aygıt bulma: yalnızca VID 0x3151 ve vendor arayüzleri.

use crate::transport::HidError;
use hidapi::HidApi;

pub const VID: u16 = 0x3151;
const PID_DONGLE: u16 = 0x5007;
const PID_WIRED: u16 = 0x4026;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Dongle,
    WiredMouse,
}

impl DeviceKind {
    /// Bu türün USB PID'i.
    pub fn pid(self) -> u16 {
        match self {
            DeviceKind::Dongle => PID_DONGLE,
            DeviceKind::WiredMouse => PID_WIRED,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub kind: DeviceKind,
    pub path: String,
    pub product: String,
}

/// Komut arayüzünü (vendor usage page, usage 2) sınıflandırır; başka her şey `None`.
/// Brif 0xFF00 diyordu ama gerçek stand 0xFFFF bildiriyor; vendor aralığının (>= 0xFF00)
/// tamamı kabul edilir.
pub fn classify(vid: u16, pid: u16, usage_page: u16, usage: u16) -> Option<DeviceKind> {
    if vid != VID || usage_page < 0xFF00 || usage != 2 {
        return None;
    }
    match pid {
        PID_DONGLE => Some(DeviceKind::Dongle),
        PID_WIRED => Some(DeviceKind::WiredMouse),
        _ => None,
    }
}

/// Komut arayüzü olan (stand / kablolu fare) aygıtları listeler.
pub fn list() -> Result<Vec<DeviceInfo>, HidError> {
    let api = HidApi::new()?;
    Ok(api
        .device_list()
        .filter_map(|d| {
            let kind = classify(d.vendor_id(), d.product_id(), d.usage_page(), d.usage())?;
            Some(DeviceInfo {
                kind,
                path: d.path().to_string_lossy().into_owned(),
                product: d.product_string().unwrap_or("").to_string(),
            })
        })
        .collect())
}

/// Pasif dinleme için vendor arayüzü tanımı (yalnızca VID 0x3151, usage page >= 0xFF00).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorInputInfo {
    pub path: String,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
    pub product: String,
}

fn is_vendor_input(vid: u16, usage_page: u16) -> bool {
    vid == VID && usage_page >= 0xFF00
}

/// VID 0x3151 ve usage page >= 0xFF00 olan HER arayüzü listeler.
pub fn list_vendor_inputs() -> Result<Vec<VendorInputInfo>, HidError> {
    let api = HidApi::new()?;
    Ok(api
        .device_list()
        .filter(|d| is_vendor_input(d.vendor_id(), d.usage_page()))
        .map(|d| VendorInputInfo {
            path: d.path().to_string_lossy().into_owned(),
            pid: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface_number: d.interface_number(),
            product: d.product_string().unwrap_or("").to_string(),
        })
        .collect())
}

/// Salt-okuma giriş dinleyicisi. Hiçbir yazma yöntemi yoktur.
pub struct VendorInput {
    dev: hidapi::HidDevice,
}

impl VendorInput {
    /// Önce orijinal sürücü korumasından geçer; çalışıyorsa hiçbir şey açılmaz.
    pub fn open(info: &VendorInputInfo) -> Result<VendorInput, HidError> {
        if crate::guard::original_driver_running() {
            return Err(HidError::OriginalDriverRunning);
        }
        let api = HidApi::new()?;
        let path = std::ffi::CString::new(info.path.as_str())
            .map_err(|_| HidError::Hid("geçersiz aygıt yolu".into()))?;
        Ok(VendorInput {
            dev: api.open_path(&path)?,
        })
    }

    /// Bir giriş raporu bekler; zaman aşımında `Ok(None)`.
    pub fn read_input(&self, timeout: std::time::Duration) -> Result<Option<Vec<u8>>, HidError> {
        let mut buf = [0u8; 256];
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        let n = self.dev.read_timeout(&mut buf, ms)?;
        Ok(if n == 0 {
            None
        } else {
            Some(buf[..n].to_vec())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_known_devices() {
        assert_eq!(
            classify(0x3151, 0x5007, 0xFF00, 2),
            Some(DeviceKind::Dongle)
        );
        assert_eq!(
            classify(0x3151, 0x4026, 0xFF00, 2),
            Some(DeviceKind::WiredMouse)
        );
    }

    #[test]
    fn classify_rejects_others() {
        assert_eq!(classify(0x3151, 0x5007, 0xFEFF, 2), None);
        assert_eq!(classify(0x3151, 0x5007, 0x0001, 2), None);
        assert_eq!(classify(0x3151, 0x5007, 0xFF00, 1), None);
        assert_eq!(classify(0x258A, 0x0049, 0xFF00, 2), None);
        assert_eq!(classify(0x3151, 0x9999, 0xFF00, 2), None);
    }

    #[test]
    fn kind_pid_roundtrip() {
        for k in [DeviceKind::Dongle, DeviceKind::WiredMouse] {
            assert_eq!(classify(VID, k.pid(), 0xFF00, 2), Some(k));
        }
    }

    #[test]
    fn vendor_input_filter() {
        assert!(is_vendor_input(0x3151, 0xFF00));
        assert!(is_vendor_input(0x3151, 0xFF01));
        assert!(!is_vendor_input(0x3151, 0x0001));
        assert!(!is_vendor_input(0x258A, 0xFF00));
    }

    #[test]
    #[ignore = "gerçek stand takılı olmalı; yalnızca aygıtları sayar"]
    fn lists_real_dongle() {
        let devs = list().unwrap();
        println!("{devs:#?}");
        assert!(devs.iter().any(|d| d.kind == DeviceKind::Dongle));
        println!("{:#?}", list_vendor_inputs().unwrap());
    }
}
