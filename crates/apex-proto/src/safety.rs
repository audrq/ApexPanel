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
}

impl fmt::Display for SafetyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SafetyError::Blocked(c) => write!(f, "yasak komut: {c} (0x{c:02X})"),
            SafetyError::NotARead(c) => write!(f, "okuma komutu değil: {c} (0x{c:02X})"),
            SafetyError::NotAllowedWrite(c) => {
                write!(f, "yazma izin listesinde değil: {c} (0x{c:02X})")
            }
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
/// MOUSE_SET_KEYMATRIX (80, tek tuş girişi), MOUSE_SET_OPTIONPARAM0 (83),
/// MOUSE_SET_OPTIONPARAM1 (84). Fn matrisi (81) dahil öteki SET yok.
pub const WRITE_ALLOWED: &[u8] = &[5, 80, 83, 84];

/// Yasak liste ve alıcı aralığı denetimi moddan ÖNCE yapılır: hiçbir mod bunları açamaz.
pub fn check(cmd: u8, mode: SafetyMode) -> Result<(), SafetyError> {
    if BLOCKED.contains(&cmd) || (cmd >= 0xF0 && !DONGLE_RANGE_ALLOWED.contains(&cmd)) {
        return Err(SafetyError::Blocked(cmd));
    }
    match mode {
        SafetyMode::ReadOnly => {
            if cmd & 0x80 == 0 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd;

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
        for c in [5u8, 80, 83, 84, 211] {
            assert!(check(c, SafetyMode::Write).is_ok(), "{c}");
        }
        for c in [81u8, 82, 37, 40, 9] {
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
