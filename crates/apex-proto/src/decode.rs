//! Cevap ve bildirim çözücüleri (G/Ç yok). Biçimler gerçek cihazda doğrulanmıştır.

use crate::cmd::{MOUSE_GET_OPTIONPARAM0, MOUSE_GET_OPTIONPARAM1};
use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Cevap beklenen başlıkla başlamıyor.
    BadHeader { expected: [u8; 2], got: [u8; 2] },
    /// Cevabın komut baytı beklenen komut değil.
    WrongCommand { expected: u8, got: u8 },
    /// Alan değeri izin verilen aralıkta ya da biçimde değil.
    OutOfRange(&'static str),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::BadHeader { expected, got } => write!(
                f,
                "beklenmeyen başlık: beklenen {:02X} {:02X}, gelen {:02X} {:02X}",
                expected[0], expected[1], got[0], got[1]
            ),
            DecodeError::WrongCommand { expected, got } => write!(
                f,
                "beklenmeyen komut baytı: beklenen {expected:02X}, gelen {got:02X}"
            ),
            DecodeError::OutOfRange(what) => write!(f, "değer aralık dışı: {what}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Cevap geçersizse true: tamamı sıfır, isteğin aynısı ya da bayat tampon (`r[0] != istek komutu`).
/// Not: alıcı durum cevabı (`AA 55 ..`) bu kurala uymaz; onu `decode_dongle_status` çözer.
pub fn is_invalid_response(req: &Packet, r: &[u8; 64]) -> bool {
    r.iter().all(|&b| b == 0) || *r == req.0 || r[0] != req.cmd()
}

/// Alıcı durum cevabı (istek 253): `AA 55 <durum> ..`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DongleStatus {
    /// `r[2]` ham değeri; anlamı doğrulanmadı.
    pub raw_state: u8,
}

pub fn decode_dongle_status(r: &[u8; 64]) -> Result<DongleStatus, DecodeError> {
    if r[0] != 0xAA || r[1] != 0x55 {
        return Err(DecodeError::BadHeader {
            expected: [0xAA, 0x55],
            got: [r[0], r[1]],
        });
    }
    Ok(DongleStatus { raw_state: r[2] })
}

/// Alıcının röle durumu (istek 0xF7, sağlamasız): `<hazır> 00 <pil%> 01 00 <boşta> 02 ..`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayStatus {
    /// `r[0] == 1`: fareden cevap hazır.
    pub ready: bool,
    /// `r[2]`: pil yüzdesi. Yüksek olasılıkla pil alanı; kullanıcı teyidi bekliyor.
    pub battery_percent: u8,
    /// `r[5] == 1`: komut işlenmiyor (boşta).
    pub idle: bool,
    /// İlk 8 ham bayt.
    pub raw: [u8; 8],
}

pub fn decode_relay_status(r: &[u8; 64]) -> Result<RelayStatus, DecodeError> {
    if r.iter().all(|&b| b == 0) {
        return Err(DecodeError::OutOfRange("boş cevap"));
    }
    if r[0] > 1 {
        return Err(DecodeError::OutOfRange("hazır bayrağı"));
    }
    if r[1] != 0 {
        return Err(DecodeError::OutOfRange("röle durumu bayt 1"));
    }
    if r[2] > 100 {
        return Err(DecodeError::OutOfRange("pil yüzdesi"));
    }
    if r[5] > 1 {
        return Err(DecodeError::OutOfRange("boşta bayrağı"));
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&r[..8]);
    Ok(RelayStatus {
        ready: r[0] == 1,
        battery_percent: r[2],
        idle: r[5] == 1,
        raw,
    })
}

/// Röle hazır mı? Yalnızca biçimi doğru bir F7 cevabı (`decode_relay_status`) ve `[0] == 1`.
/// Bayat ya da yabancı tampon (ör. 208 cevabı `01 00 F0 00 ..`) hazır sayılmaz.
pub fn relay_ready(r: &[u8; 64]) -> bool {
    decode_relay_status(r).is_ok_and(|s| s.ready)
}

fn expect_cmd(r: &[u8; 64], cmd: u8) -> Result<(), DecodeError> {
    if r[0] != cmd {
        return Err(DecodeError::WrongCommand {
            expected: cmd,
            got: r[0],
        });
    }
    Ok(())
}

/// DPI kademeleri (MOUSE_GET_OPTIONPARAM1 cevabı).
pub const DPI_MIN: u32 = 50;
pub const DPI_MAX: u32 = 42_000;
pub const DPI_STEP: u32 = 50;
pub const MAX_DPI_STAGES: usize = 8;

/// Fabrika varsayılan kademe renkleri (`212` `[40..64]`).
pub const DEFAULT_STAGE_COLORS: [[u8; 3]; MAX_DPI_STAGES] = [
    [0xFF, 0x00, 0x00],
    [0x00, 0xFF, 0x00],
    [0x00, 0x00, 0xFF],
    [0x00, 0xFF, 0xFF],
    [0xFF, 0xFF, 0x00],
    [0xFF, 0x00, 0xFF],
    [0xFF, 0x00, 0xFF],
    [0xFF, 0xFF, 0xFF],
];

/// Etkin (sıfır olmayan) bir DPI değeri geçerli mi?
pub fn is_valid_dpi_value(v: u32) -> bool {
    (DPI_MIN..=DPI_MAX).contains(&v) && v.is_multiple_of(DPI_STEP)
}

/// Fiziksel yuva DPI değeri geçerli mi (`0` = kapalı boşluk, aksi halde `50..=42000` ve `50`'nin katı).
pub fn is_valid_slot_dpi(v: u32) -> bool {
    v == 0 || is_valid_dpi_value(v)
}

/// Kullanıcı girişini en yakın `50` katına yuvarlar ve `50..=42000` aralığına kırpar (`0` asla kapalıya dönmez).
pub fn round_dpi(v: u32) -> u32 {
    ((v.saturating_add(DPI_STEP / 2 - 1) / DPI_STEP) * DPI_STEP).clamp(DPI_MIN, DPI_MAX)
}

/// Sınır sonrası yapılandırma değerini doğrular: `0` kapalı yuvayı korur, sıfır olmayanı `round_dpi` ile düzeltir.
pub fn sanitize_slot_dpi(v: u32) -> u32 {
    if v == 0 {
        0
    } else {
        round_dpi(v)
    }
}

/// İlk etkin (sıfır olmayan) fiziksel DPI yuvasının dizini.
pub fn first_enabled_stage(stages: &[u32]) -> Option<u8> {
    stages
        .iter()
        .position(|&v| v != 0)
        .and_then(|i| u8::try_from(i).ok())
}

/// Etkin (sıfır olmayan) fiziksel DPI yuvası sayısı.
pub fn enabled_stage_count(stages: &[u32]) -> usize {
    stages.iter().filter(|&&v| v != 0).count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiStages {
    pub profile: u8,
    /// Etkin fiziksel kademe (0 tabanlı, her zaman sıfır olmayan bir yuvayı gösterir).
    pub active: u8,
    pub max_stages: u8,
    /// `r[8..24]` u16 LE (`0..max_stages`); `0` kapalı fiziksel yuva, `50..=42000` etkin X DPI.
    pub stages: Vec<u32>,
    /// `r[24..40]` u16 LE (`0..max_stages`); `0` kapalı fiziksel yuva, `50..=42000` etkin Y DPI.
    pub stages_y: Vec<u32>,
    /// `r[40..64]` 8 fiziksel yuvanın RGB renkleri.
    pub colors: [[u8; 3]; MAX_DPI_STAGES],
}

pub fn decode_dpi(r: &[u8; 64]) -> Result<DpiStages, DecodeError> {
    expect_cmd(r, MOUSE_GET_OPTIONPARAM1)?;
    if r[8..].iter().all(|&b| b == 0) {
        return Err(DecodeError::OutOfRange("yalnızca komut yankısı, veri yok"));
    }
    if r[1] > PROFILE_MAX {
        return Err(DecodeError::OutOfRange("profil"));
    }
    if !(1..=MAX_DPI_STAGES as u8).contains(&r[3]) {
        return Err(DecodeError::OutOfRange("kademe üst sınırı"));
    }
    let max = usize::from(r[3]);
    let mut stages = Vec::with_capacity(max);
    let mut stages_y = Vec::with_capacity(max);
    for i in 0..MAX_DPI_STAGES {
        let x = u32::from(u16::from_le_bytes([r[8 + 2 * i], r[9 + 2 * i]]));
        let raw_y = u32::from(u16::from_le_bytes([r[24 + 2 * i], r[25 + 2 * i]]));
        if i >= max {
            if x != 0 || raw_y != 0 {
                return Err(DecodeError::OutOfRange("kademe sayısı üst sınırı aşıyor"));
            }
            continue;
        }
        if x == 0 {
            if raw_y != 0 {
                return Err(DecodeError::OutOfRange("DPI değeri"));
            }
            stages.push(0);
            stages_y.push(0);
            continue;
        }
        let y = if raw_y == 0 { x } else { raw_y };
        if !is_valid_dpi_value(x) || !is_valid_dpi_value(y) {
            return Err(DecodeError::OutOfRange("DPI değeri"));
        }
        stages.push(x);
        stages_y.push(y);
    }
    if enabled_stage_count(&stages) == 0 {
        return Err(DecodeError::OutOfRange("DPI değeri"));
    }
    let active_idx = usize::from(r[2]);
    if active_idx >= stages.len() || stages[active_idx] == 0 {
        return Err(DecodeError::OutOfRange("etkin DPI kademesi"));
    }
    let mut colors = [[0u8; 3]; MAX_DPI_STAGES];
    for (i, slot) in colors.iter_mut().enumerate() {
        slot.copy_from_slice(&r[40 + 3 * i..43 + 3 * i]);
    }
    Ok(DpiStages {
        profile: r[1],
        active: r[2],
        max_stages: r[3],
        stages,
        stages_y,
        colors,
    })
}

/// Alan aralıkları: hem çözücü hem kodlayıcı aynı sınırları kullanır.
pub(crate) const PROFILE_MAX: u8 = 7;
pub(crate) const DEBOUNCE_MAX: u8 = 50;
pub(crate) const SENSITIVITY_RANGE: std::ops::RangeInclusive<u8> = 1..=200;
pub(crate) const LIFT_MAX: u8 = 10;

/// Uyku süreleri (saniye), `r[40..48]` 4 × u16 LE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SleepTimes {
    pub bt_s: u16,
    pub bt_deep_s: u16,
    pub rf_s: u16,
    pub rf_deep_s: u16,
}

/// Fare ayarları (MOUSE_GET_OPTIONPARAM0 cevabı); ışık alt alanları çözülmedi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseOptions {
    pub profile: u8,
    /// Tarama hızı (Hz); tanınmayan kod `decode_options0` içinde hatadır.
    pub report_rate_hz: u32,
    /// `r[9]` ham tarama hızı kodu.
    pub rate_code: u8,
    pub debounce_ms: u8,
    pub x_sensitivity: u8,
    pub y_sensitivity: u8,
    pub lift_cutoff: u8,
    pub angle_snap: bool,
    /// `r[12..14]` u16 LE bayraklar (bit0 ışık kapalı, bit1 tekerlek ışığı kapalı, bit2 yumuşatma,
    /// bit3 LED seçimi, bit4 güç tasarrufu).
    pub flags: u16,
    pub sleep: SleepTimes,
}

/// Tarama hızı kodu -> Hz; tanınmayan kod için `None`.
pub(crate) fn rate_hz(code: u8) -> Option<u32> {
    match code {
        1 => Some(1000),
        2 => Some(500),
        4 => Some(250),
        8 => Some(125),
        0x81 => Some(8000),
        0x82 => Some(4000),
        0x84 => Some(2000),
        _ => None,
    }
}

fn le16(r: &[u8; 64], i: usize) -> u16 {
    u16::from_le_bytes([r[i], r[i + 1]])
}

pub fn decode_options0(r: &[u8; 64]) -> Result<MouseOptions, DecodeError> {
    expect_cmd(r, MOUSE_GET_OPTIONPARAM0)?;
    if r[8..].iter().all(|&b| b == 0) {
        return Err(DecodeError::OutOfRange("yalnızca komut yankısı, veri yok"));
    }
    let report_rate_hz = rate_hz(r[9]).ok_or(DecodeError::OutOfRange("tarama hızı"))?;
    if r[8] > PROFILE_MAX {
        return Err(DecodeError::OutOfRange("profil"));
    }
    if r[10] > DEBOUNCE_MAX {
        return Err(DecodeError::OutOfRange("debounce"));
    }
    if !SENSITIVITY_RANGE.contains(&r[50]) || !SENSITIVITY_RANGE.contains(&r[51]) {
        return Err(DecodeError::OutOfRange("x/y hassasiyeti"));
    }
    if r[52] > LIFT_MAX {
        return Err(DecodeError::OutOfRange("kaldırma mesafesi"));
    }
    if r[53] > 1 {
        return Err(DecodeError::OutOfRange("açı yakalama"));
    }
    Ok(MouseOptions {
        profile: r[8],
        report_rate_hz,
        rate_code: r[9],
        debounce_ms: r[10],
        x_sensitivity: r[50],
        y_sensitivity: r[51],
        lift_cutoff: r[52],
        angle_snap: r[53] == 1,
        flags: le16(r, 12),
        sleep: SleepTimes {
            bt_s: le16(r, 40),
            bt_deep_s: le16(r, 42),
            rf_s: le16(r, 44),
            rf_deep_s: le16(r, 46),
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// DPI kademesi değişti (0 tabanlı).
    DpiStage(u8),
    /// Anlamı bilinmeyen başka 0x05 raporu.
    Other,
}

/// MI_01 COL04 4 baytlık giriş raporu: `05 0C <kademe> 00` = DPI kademesi.
pub fn decode_input_report(b: &[u8]) -> Option<InputEvent> {
    if b.len() < 3 || b[0] != 0x05 {
        return None;
    }
    if b[1] == 0x0C {
        return if b[2] > 7 {
            None
        } else {
            Some(InputEvent::DpiStage(b[2]))
        };
    }
    Some(InputEvent::Other)
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! docs/captures/mouse-relay.txt'teki gerçek röle cevapları (tam 64 bayt).

    pub fn real_211() -> [u8; 64] {
        let mut r = [0u8; 64];
        let head: [u8; 16] = [
            0xD3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2C, 0x00, 0x82, 0x04, 0x00, 0x04, 0x00,
            0x0C, 0x01,
        ];
        r[..16].copy_from_slice(&head);
        r[16] = 0x01;
        r[24..32].copy_from_slice(&[0x01, 0x04, 0x04, 0x07, 0x00, 0xD4, 0xFF, 0x00]);
        r[40..46].copy_from_slice(&[0x14, 0x00, 0x00, 0x00, 0x2C, 0x01]);
        r[50] = 0x64;
        r[51] = 0x64;
        r[53] = 0x01;
        r
    }

    pub fn real_212() -> [u8; 64] {
        let mut r = [0u8; 64];
        let v: [u8; 64] = [
            0xD4, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x2B, 0x90, 0x01, 0x20, 0x03, 0xB0, 0x04,
            0x40, 0x06, 0x60, 0x09, 0x80, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x90, 0x01, 0x20, 0x03,
            0xB0, 0x04, 0x40, 0x06, 0x60, 0x09, 0x80, 0x0C, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x3B,
            0x30, 0x00, 0xD4, 0xFF, 0x34, 0xC7, 0x59, 0xFF, 0xCC, 0x00, 0xAF, 0x52, 0xDE, 0xFF,
            0x95, 0x00, 0xFF, 0x2D, 0x55, 0xFF, 0xFF, 0xFF,
        ];
        r.copy_from_slice(&v);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(head: &[u8]) -> [u8; 64] {
        let mut r = [0u8; 64];
        r[..head.len()].copy_from_slice(head);
        r
    }

    #[test]
    fn valid_responses() {
        assert!(!is_invalid_response(
            &Packet::new(165),
            &resp(&[0xA5, 0x01])
        ));
        assert!(!is_invalid_response(
            &Packet::new(173),
            &resp(&[0xAD, 0x04, 0x01])
        ));
    }

    #[test]
    fn stale_zero_and_echo_invalid() {
        assert!(is_invalid_response(&Packet::new(211), &resp(&[0xA5, 0x01])));
        assert!(is_invalid_response(&Packet::new(211), &[0u8; 64]));
        let p = Packet::new(165);
        assert!(is_invalid_response(&p, &p.0));
    }

    #[test]
    fn dongle_status() {
        let s = decode_dongle_status(&resp(&[0xAA, 0x55, 0x01])).unwrap();
        assert_eq!(s.raw_state, 1);
        let e = decode_dongle_status(&resp(&[0xA5, 0x01])).unwrap_err();
        assert!(e.to_string().contains("AA 55"));
    }

    #[test]
    fn input_reports() {
        assert_eq!(
            decode_input_report(&[0x05, 0x0C, 0x03, 0x00]),
            Some(InputEvent::DpiStage(3))
        );
        assert_eq!(
            decode_input_report(&[0x05, 0x0F, 0x01, 0x00]),
            Some(InputEvent::Other)
        );
        assert_eq!(decode_input_report(&[0x05, 0x0C, 0x08, 0x00]), None);
        assert_eq!(decode_input_report(&[0x05, 0x0C]), None);
        assert_eq!(decode_input_report(&[0x06, 0x0C, 0x01]), None);
    }

    use super::fixtures::{real_211, real_212};

    #[test]
    fn relay_status_real_answers() {
        let s = decode_relay_status(&resp(&[0x01, 0x00, 0x58, 0x01, 0x00, 0x01, 0x02])).unwrap();
        assert!(s.ready && s.idle);
        assert_eq!(s.battery_percent, 88);
        assert_eq!(s.raw[..7], [0x01, 0x00, 0x58, 0x01, 0x00, 0x01, 0x02]);
        let s = decode_relay_status(&resp(&[0x00, 0x00, 0x57, 0x01, 0x00, 0x00, 0x02])).unwrap();
        assert!(!s.ready && !s.idle);
        assert_eq!(s.battery_percent, 87);
        assert_eq!(
            decode_relay_status(&resp(&[0x01, 0x00, 101])),
            Err(DecodeError::OutOfRange("pil yüzdesi"))
        );
        assert!(decode_relay_status(&resp(&[0x01, 0x00, 100])).is_ok());
    }

    #[test]
    fn relay_ready_only_for_well_formed_status() {
        assert!(relay_ready(&resp(&[
            0x01, 0x00, 0x58, 0x01, 0x00, 0x01, 0x02
        ])));
        assert!(!relay_ready(&resp(&[
            0x00, 0x00, 0x58, 0x01, 0x00, 0x00, 0x02
        ])));
        // Bayat 208 tamponu `01 00 F0 00 ..` ile başlar: hazır sayılmamalı.
        assert!(!relay_ready(&resp(&[
            0x01, 0x00, 0xF0, 0x00, 0x01, 0x00, 0xF1
        ])));
        assert!(!relay_ready(&[0u8; 64]));
    }

    #[test]
    fn relay_status_rejects_foreign_buffers() {
        assert!(decode_relay_status(&[0u8; 64]).is_err());
        assert!(decode_relay_status(&resp(&[0x80, 0x00, 0x03])).is_err());
        assert!(decode_relay_status(&resp(&[0xA5, 0x01])).is_err());
        assert!(decode_relay_status(&resp(&[0xAA, 0x55, 0x01])).is_err());
        assert!(decode_relay_status(&resp(&[0x01, 0x01, 0x58, 0x01, 0x00, 0x01])).is_err());
        assert!(decode_relay_status(&resp(&[0x01, 0x00, 0x58, 0x01, 0x00, 0x02])).is_err());
    }

    #[test]
    fn dpi_contiguity_max_and_bounds() {
        let with = |vals: &[u16], active: u8, max: u8| {
            let mut r = [0u8; 64];
            r[0] = 0xD4;
            r[2] = active;
            r[3] = max;
            for (i, v) in vals.iter().enumerate() {
                r[8 + 2 * i..10 + 2 * i].copy_from_slice(&v.to_le_bytes());
            }
            r
        };
        // Sparse physical gaps (0 followed by enabled stages) are valid on Pan1080 / AJ159 APEX.
        let sparse = decode_dpi(&with(&[0, 800, 1000, 0, 0, 0, 0, 0], 2, 8)).unwrap();
        assert_eq!(sparse.stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(sparse.stages_y, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(sparse.active, 2);
        // Active stage pointing to a 0 gap or all-zero stage table is rejected.
        assert_eq!(
            decode_dpi(&with(&[0, 800, 1000, 0, 0, 0, 0, 0], 0, 8)),
            Err(DecodeError::OutOfRange("etkin DPI kademesi"))
        );
        assert!(decode_dpi(&with(&[0, 0, 0, 0], 0, 4)).is_err());
        assert!(decode_dpi(&with(&[400, 0, 800], 2, 8)).is_ok());
        assert!(decode_dpi(&with(&[400, 800], 0, 0)).is_err());
        assert!(decode_dpi(&with(&[400, 800], 0, 9)).is_err());
        // Kademe sayısı üst sınırı aşamaz.
        assert_eq!(
            decode_dpi(&with(&[400, 800], 0, 1)),
            Err(DecodeError::OutOfRange("kademe sayısı üst sınırı aşıyor"))
        );
        assert!(decode_dpi(&with(&[400, 800], 0, 2)).is_ok());
        assert!(decode_dpi(&with(&[50, 42000], 1, 8)).is_ok());
        assert!(decode_dpi(&with(&[42050], 0, 8)).is_err());
        assert!(decode_dpi(&with(&[25], 0, 8)).is_err());
    }

    #[test]
    fn options0_echo_only_is_error() {
        let mut r = [0u8; 64];
        r[0] = 0xD3;
        r[7] = 0x2C;
        assert!(decode_options0(&r).is_err());
    }

    #[test]
    fn dpi_real_answer() {
        let d = decode_dpi(&real_212()).unwrap();
        assert_eq!(d.stages, vec![400, 800, 1200, 1600, 2400, 3200, 0, 0]);
        assert_eq!(d.stages_y, vec![400, 800, 1200, 1600, 2400, 3200, 0, 0]);
        assert_eq!((d.profile, d.active, d.max_stages), (0, 1, 8));
        assert_eq!(d.colors[0], [0xFF, 0x3B, 0x30]);

        // Exact live AJ159 APEX 3151:5007 (F1 ID 1759) sparse 212 capture.
        let mut live = [0u8; 64];
        live[..8].copy_from_slice(&[212, 0, 2, 8, 0, 0, 0, 43]);
        for (i, dpi) in [0u16, 800, 1000, 0, 0, 0, 0, 0].into_iter().enumerate() {
            let b = dpi.to_le_bytes();
            live[8 + 2 * i..10 + 2 * i].copy_from_slice(&b);
            live[24 + 2 * i..26 + 2 * i].copy_from_slice(&b);
        }
        for (i, rgb) in DEFAULT_STAGE_COLORS.into_iter().enumerate() {
            live[40 + 3 * i..43 + 3 * i].copy_from_slice(&rgb);
        }
        let d_live = decode_dpi(&live).unwrap();
        assert_eq!((d_live.profile, d_live.active, d_live.max_stages), (0, 2, 8));
        assert_eq!(d_live.stages, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(d_live.stages_y, vec![0, 800, 1000, 0, 0, 0, 0, 0]);
        assert_eq!(d_live.colors, DEFAULT_STAGE_COLORS);
    }

    #[test]
    fn dpi_error_paths() {
        let mut r = real_212();
        r[8] = 0x91; // 401
        assert_eq!(decode_dpi(&r), Err(DecodeError::OutOfRange("DPI değeri")));
        let mut r = real_212();
        r[0] = 0xD3;
        assert!(matches!(
            decode_dpi(&r),
            Err(DecodeError::WrongCommand { .. })
        ));
        let mut r = real_212();
        r[2] = 6; // 6 kademe var, indeks 0..=5
        assert_eq!(
            decode_dpi(&r),
            Err(DecodeError::OutOfRange("etkin DPI kademesi"))
        );
        let mut r = real_212();
        r[8] = 0x10; // 16 DPI < 50
        r[9] = 0;
        assert!(decode_dpi(&r).is_err());
        let mut r = real_212();
        r[8] = 0xFF;
        r[9] = 0xFF; // 65535 > 42000
        assert!(decode_dpi(&r).is_err());
    }

    #[test]
    fn options0_real_answer() {
        let o = decode_options0(&real_211()).unwrap();
        assert_eq!(o.report_rate_hz, 4000);
        assert_eq!(o.rate_code, 0x82);
        assert_eq!(o.flags, 0x0004);
        assert_eq!(
            o.sleep,
            SleepTimes {
                bt_s: 20,
                bt_deep_s: 0,
                rf_s: 300,
                rf_deep_s: 0
            }
        );
        assert_eq!(o.debounce_ms, 4);
        assert_eq!((o.profile, o.x_sensitivity, o.y_sensitivity), (0, 100, 100));
        assert_eq!(o.lift_cutoff, 0);
        assert!(o.angle_snap);
        for (code, hz) in [
            (1u8, 1000u32),
            (2, 500),
            (4, 250),
            (8, 125),
            (0x81, 8000),
            (0x84, 2000),
        ] {
            let mut r = real_211();
            r[9] = code;
            assert_eq!(decode_options0(&r).unwrap().report_rate_hz, hz);
        }
        let mut r = real_211();
        r[0] = 0xD4;
        assert!(matches!(
            decode_options0(&r),
            Err(DecodeError::WrongCommand { .. })
        ));
    }

    #[test]
    fn options0_ranges() {
        let bad = |i: usize, v: u8, what: &'static str| {
            let mut r = real_211();
            r[i] = v;
            assert_eq!(
                decode_options0(&r),
                Err(DecodeError::OutOfRange(what)),
                "[{i}]={v}"
            );
        };
        bad(9, 0x55, "tarama hızı");
        bad(10, 51, "debounce");
        bad(50, 0, "x/y hassasiyeti");
        bad(50, 201, "x/y hassasiyeti");
        bad(51, 0, "x/y hassasiyeti");
        bad(51, 201, "x/y hassasiyeti");
        bad(52, 11, "kaldırma mesafesi");
        bad(53, 2, "açı yakalama");
        bad(8, 8, "profil");
        // Sınır değerleri geçerli.
        let mut r = real_211();
        r[8] = 7;
        r[10] = 50;
        r[50] = 200;
        r[51] = 1;
        r[52] = 10;
        assert!(decode_options0(&r).is_ok());
    }
}
