use crate::cmd::{GETTFTLCDDATA, SETTFTLCDDATA, SET_OLEDCLOCK};
use crate::packet::Packet;
use crate::screen::{erase_packet, valid_frame, valid_time, ClockTime, CHUNK, SCREEN_H, SCREEN_W};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyMode {
    ReadOnly,
    /// Okumalara ek olarak yalnızca `WRITE_ALLOWED` içindeki SET komutlarına izin verir.
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyError {
    Blocked(u8),
    NotARead(u8),
    /// Yazma modunda bile izin listesinde olmayan SET komutu.
    NotAllowedWrite(u8),
    /// İzinli komut, ama paketin yükü sınırların dışında (`check_packet`).
    BadPayload(u8),
}

impl fmt::Display for SafetyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SafetyError::Blocked(c) => write!(f, "yasak komut: {c} (0x{c:02X})"),
            SafetyError::NotARead(c) => write!(f, "okuma komutu değil: {c} (0x{c:02X})"),
            SafetyError::NotAllowedWrite(c) => {
                write!(f, "yazma izin listesinde değil: {c} (0x{c:02X})")
            }
            SafetyError::BadPayload(c) => write!(f, "geçersiz paket yükü: {c} (0x{c:02X})"),
        }
    }
}

impl std::error::Error for SafetyError {}

/// Her modda yasak komutlar (0xFE salt-okuma modunda da engelli).
pub const BLOCKED: &[u8] = &[
    0, 1, 2, 44, 48, 49, 64, 65, 67, 68, 127, 172, 176, 177, 192, 193, 195, 196, 254,
];

/// Alıcının kendi komut alanı (0xF0-0xFF) GET = SET | 0x80 kuralına uymaz (`FE 40`, `F6 05`
/// ayar komutlarıdır). Bu aralıkta yalnızca doğrulanmış okumalar geçer: F1, F7 (röle durumu),
/// FC (röle oku), FD (alıcı durumu). Aralıktaki öteki her değer yasaktır.
pub const DONGLE_RANGE_ALLOWED: &[u8] = &[0xF1, 0xF7, 0xFC, 0xFD];

/// Yazma modunda GET'lere ek olarak izin verilen tek SET komutları: SET_PROFILE (5),
/// SETTFTLCDDATA (37, stand ekranı verisi), SET_OLEDCLOCK (40), MOUSE_SET_KEYMATRIX (80, tek tuş
/// girişi), MOUSE_SET_OPTIONPARAM0 (83), MOUSE_SET_OPTIONPARAM1 (84) ve GET biçimli olduğu halde
/// yazma sayılan 165. Fn matrisi (81) dahil öteki SET yok.
pub const WRITE_ALLOWED: &[u8] = &[5, 37, 40, 80, 83, 84, 165];

/// GET biçimli olduğu halde yazma sayılan komutlar: 165 ekran yüklemesini başlatır (flash).
const WRITE_LIKE_GETS: &[u8] = &[GETTFTLCDDATA];

/// Yasak liste ve alıcı aralığı denetimi moddan ÖNCE yapılır: hiçbir mod bunları açamaz.
pub fn check(cmd: u8, mode: SafetyMode) -> Result<(), SafetyError> {
    if BLOCKED.contains(&cmd) || (cmd >= 0xF0 && !DONGLE_RANGE_ALLOWED.contains(&cmd)) {
        return Err(SafetyError::Blocked(cmd));
    }
    match mode {
        SafetyMode::ReadOnly => {
            if cmd & 0x80 == 0 || WRITE_LIKE_GETS.contains(&cmd) {
                Err(SafetyError::NotARead(cmd))
            } else {
                Ok(())
            }
        }
        SafetyMode::Write => {
            if cmd & 0x80 != 0 || WRITE_ALLOWED.contains(&cmd) {
                Ok(())
            } else {
                Err(SafetyError::NotAllowedWrite(cmd))
            }
        }
    }
}

/// `check` + ekran (37, 165) ve saat (40) paketlerinin yük sınırları. Taşıyıcı bunu kullanır:
/// paket hangi yoldan kurulmuş olursa olsun sınır dışı yük aygıta gitmez.
pub fn check_packet(p: &Packet, mode: SafetyMode) -> Result<(), SafetyError> {
    check(p.cmd(), mode)?;
    let payload_ok = match p.cmd() {
        SETTFTLCDDATA => data_payload_ok(&p.0),
        GETTFTLCDDATA => prepare_payload_ok(&p.0),
        SET_OLEDCLOCK => clock_payload_ok(&p.0),
        _ => return Ok(()),
    };
    // BIT7 (ters toplam): p[0..=7] toplamı 0xFF eder.
    let sum = p.0[..8].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if payload_ok && sum == 0xFF {
        Ok(())
    } else {
        Err(SafetyError::BadPayload(p.cmd()))
    }
}

/// Ekran silme (172) için tek kapı: `BLOCKED` içinde kalır; `check`/`check_packet` her zaman
/// reddeder. Yalnızca yazma kipinde ve `erase_packet` ile birebir aynı paket geçer
/// (`Transport::erase_screen`; röle yolu bunu kullanmaz).
pub fn check_erase(p: &Packet, mode: SafetyMode) -> Result<(), SafetyError> {
    if mode == SafetyMode::Write && *p == erase_packet() {
        Ok(())
    } else {
        Err(SafetyError::Blocked(p.cmd()))
    }
}

/// Tam ekran RGB565 uzunluğu.
const MAX_DATA: usize = SCREEN_W as usize * SCREEN_H as usize * 2;

fn prepare_payload_ok(b: &[u8; 64]) -> bool {
    let [left, top, right, bottom] = [b[8], b[9], b[10], b[11]].map(u16::from);
    let len = usize::from(u16::from_le_bytes([b[4], b[5]]));
    valid_frame(b[1], b[2])
        && (b[2] != 1 || b[3] == 0)
        && b[6] == 0
        && b[18..].iter().all(|&x| x == 0)
        && b[12..18].iter().all(|&x| x == 0) // dikdörtgen ve uzunluğun yüksek baytları
        && left < right
        && right <= SCREEN_W
        && top < bottom
        && bottom <= SCREEN_H
        && len == usize::from(right - left) * usize::from(bottom - top) * 2
}

fn data_payload_ok(b: &[u8; 64]) -> bool {
    let seq = usize::from(u16::from_le_bytes([b[4], b[5]]));
    let n = usize::from(b[6]);
    valid_frame(b[1], b[2])
        && seq < MAX_DATA.div_ceil(CHUNK)
        && (1..=CHUNK).contains(&n)
        && b[8 + n..].iter().all(|&x| x == 0)
}

fn clock_payload_ok(b: &[u8; 64]) -> bool {
    let t = ClockTime {
        year: u16::from_be_bytes([b[8], b[9]]),
        month: b[10],
        day: b[11],
        hour: b[12],
        minute: b[13],
        second: b[14],
    };
    b[1..7].iter().chain(&b[15..]).all(|&x| x == 0)
        && (2000..=2099).contains(&t.year)
        && valid_time(&t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
    use crate::cmd;
    use crate::screen::{clock_packet, data_packets, prepare_packet, ClockTime, FrameHeader, Rect};

    #[test]
    fn readonly_allows_get() {
        assert!(check(cmd::GET_REV, SafetyMode::ReadOnly).is_ok());
        assert!(check(211, SafetyMode::ReadOnly).is_ok());
    }

    #[test]
    fn readonly_rejects_set() {
        assert!(check(83, SafetyMode::ReadOnly).is_err());
        assert!(check(37, SafetyMode::ReadOnly).is_err());
    }

    #[test]
    fn blocked_always_rejected() {
        for c in [
            0u8, 1, 2, 44, 48, 49, 64, 65, 67, 68, 127, 172, 176, 177, 192, 193, 195, 196, 254,
        ] {
            assert!(check(c, SafetyMode::ReadOnly).is_err(), "{c}");
        }
    }

    #[test]
    fn dongle_range_f6_blocked() {
        assert_eq!(
            check(246, SafetyMode::ReadOnly),
            Err(SafetyError::Blocked(246))
        );
    }

    #[test]
    fn dongle_range_only_allowlist_passes() {
        for c in 0xF0u8..=0xFF {
            let r = check(c, SafetyMode::ReadOnly);
            if [0xF1, 0xF7, 0xFC, 0xFD].contains(&c) {
                assert!(r.is_ok(), "{c:02X}");
            } else {
                assert_eq!(r, Err(SafetyError::Blocked(c)), "{c:02X}");
            }
        }
    }

    #[test]
    fn write_allows_only_allowlist() {
        for c in [5u8, 37, 40, 80, 83, 84, 165, 211] {
            assert!(check(c, SafetyMode::Write).is_ok(), "{c}");
        }
        for c in [81u8, 82, 9, 24, 25, 36, 41, 42] {
            assert_eq!(
                check(c, SafetyMode::Write),
                Err(SafetyError::NotAllowedWrite(c)),
                "{c}"
            );
        }
    }

    #[test]
    fn blocked_rejected_in_write_mode() {
        for &c in BLOCKED {
            assert_eq!(
                check(c, SafetyMode::Write),
                Err(SafetyError::Blocked(c)),
                "{c}"
            );
        }
        for c in 0xF0u8..=0xFF {
            let r = check(c, SafetyMode::Write);
            if DONGLE_RANGE_ALLOWED.contains(&c) {
                assert!(r.is_ok(), "{c:02X}");
            } else {
                assert_eq!(r, Err(SafetyError::Blocked(c)), "{c:02X}");
            }
        }
    }

    #[test]
    fn readonly_still_rejects_writes() {
        for c in WRITE_ALLOWED {
            assert_eq!(
                check(*c, SafetyMode::ReadOnly),
                Err(SafetyError::NotARead(*c)),
                "{c}"
            );
        }
    }

    #[test]
    fn prepare_read_is_write_like() {
        // 165 GET biçimli ama flash'a yazan akışı başlatır: salt-okuma kipinde geçmez.
        assert_eq!(
            check(165, SafetyMode::ReadOnly),
            Err(SafetyError::NotARead(165))
        );
        assert!(check(165, SafetyMode::Write).is_ok());
    }

    fn sum(mut p: Packet) -> Packet {
        apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
        p
    }

    /// Geçerli paketi değiştirip sağlamayı yeniler: ret sebebi sağlama değil, alan olsun.
    fn with(p: Packet, at: usize, v: u8) -> Packet {
        let mut q = p;
        q.0[at] = v;
        sum(q)
    }

    fn header(index: u8, count: u8) -> FrameHeader {
        FrameHeader {
            index,
            count,
            delay_ms: 0,
            rect: Rect {
                left: 0,
                top: 0,
                right: 128,
                bottom: 128,
            },
        }
    }

    fn rejected(p: Packet, why: &str) {
        assert_eq!(
            check_packet(&p, SafetyMode::Write),
            Err(SafetyError::BadPayload(p.cmd())),
            "{why}"
        );
    }

    #[test]
    fn check_packet_accepts_built_packets() {
        for (i, n) in [(0u8, 1u8), (4, 1), (0, 2), (193, 194)] {
            let p = prepare_packet(&header(i, n)).unwrap();
            assert!(check_packet(&p, SafetyMode::Write).is_ok(), "{i}/{n}");
        }
        for p in data_packets(&header(0, 1), &vec![0xAB; 32768]).unwrap() {
            assert!(check_packet(&p, SafetyMode::Write).is_ok());
        }
        let t = ClockTime {
            year: 2026,
            month: 12,
            day: 14,
            hour: 0,
            minute: 0,
            second: 0,
        };
        let p = clock_packet(&t).unwrap();
        assert!(check_packet(&p, SafetyMode::Write).is_ok());
        // Yük sınırı olmayan komutlar yalnızca `check`ten geçer.
        assert!(check_packet(&Packet::new(211), SafetyMode::ReadOnly).is_ok());
        assert_eq!(
            check_packet(&Packet::new(44), SafetyMode::Write),
            Err(SafetyError::Blocked(44))
        );
        assert_eq!(
            check_packet(
                &prepare_packet(&header(0, 1)).unwrap(),
                SafetyMode::ReadOnly
            ),
            Err(SafetyError::NotARead(165))
        );
    }

    #[test]
    fn check_packet_rejects_bad_prepare() {
        let p = prepare_packet(&header(0, 1)).unwrap();
        let mut q = p;
        q.0[7] ^= 1;
        rejected(q, "sağlama");
        rejected(with(p, 10, 129), "right");
        rejected(with(p, 8, 128), "left >= right");
        rejected(with(p, 9, 128), "top >= bottom");
        for at in 12..18 {
            rejected(with(p, at, 1), "yüksek bayt");
        }
        rejected(with(p, 5, 0x7E), "uzunluk");
        rejected(with(p, 1, 5), "katman");
        rejected(with(p, 2, 0), "count 0");
        rejected(with(p, 2, 195), "count 195");
        rejected(with(with(p, 2, 3), 1, 3), "index >= count");
        rejected(with(p, 3, 1), "tek karede gecikme");
        for at in [6, 18, 63] {
            rejected(with(p, at, 1), "boş alan");
        }
    }

    #[test]
    fn check_packet_rejects_bad_data() {
        let p = data_packets(&header(0, 1), &vec![0xAB; 32768]).unwrap()[585];
        rejected(with(p, 4, 0x4A), "sıra 586");
        rejected(with(p, 6, 0), "boş");
        rejected(with(p, 6, 57), "uzun");
        rejected(with(p, 63, 1), "kuyruk");
        rejected(with(p, 1, 5), "katman");
        rejected(with(p, 2, 0), "count");
        let mut q = p;
        q.0[7] ^= 1;
        rejected(q, "sağlama");
    }

    #[test]
    fn check_packet_rejects_bad_clock() {
        let t = ClockTime {
            year: 2026,
            month: 12,
            day: 14,
            hour: 1,
            minute: 2,
            second: 3,
        };
        let p = clock_packet(&t).unwrap();
        rejected(with(p, 10, 13), "ay");
        rejected(with(p, 11, 32), "gün");
        rejected(with(p, 12, 24), "saat");
        rejected(with(p, 13, 60), "dakika");
        rejected(with(p, 14, 60), "saniye");
        rejected(with(p, 8, 0x09), "yıl");
        rejected(Packet::new(40), "boş paket");
        for at in [1, 6, 15, 63] {
            rejected(with(p, at, 1), "boş alan");
        }
    }

    #[test]
    fn erase_passes_only_as_exact_write_packet() {
        let p = erase_packet();
        assert_eq!((p.0[0], p.0[7]), (172, 0xFF - 172));
        assert!(check_erase(&p, SafetyMode::Write).is_ok());
        assert!(check_erase(&p, SafetyMode::ReadOnly).is_err());
        assert!(
            check_packet(&p, SafetyMode::Write).is_err(),
            "genel yol kapalı"
        );
        for at in [1, 6, 7, 8, 63] {
            let mut q = p;
            q.0[at] ^= 1;
            assert!(check_erase(&q, SafetyMode::Write).is_err(), "{at}");
        }
        for c in [44u8, 48, 37] {
            assert!(
                check_erase(&Packet::new(c), SafetyMode::Write).is_err(),
                "{c}"
            );
        }
    }

    #[test]
    fn error_messages() {
        assert!(check(0, SafetyMode::ReadOnly)
            .unwrap_err()
            .to_string()
            .contains("yasak"));
        assert!(check(83, SafetyMode::ReadOnly)
            .unwrap_err()
            .to_string()
            .contains("okuma komutu değil"));
    }
}
