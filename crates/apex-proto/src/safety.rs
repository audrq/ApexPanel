use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyMode {
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyError {
    Blocked(u8),
    NotARead(u8),
}

impl fmt::Display for SafetyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SafetyError::Blocked(c) => write!(f, "yasak komut: {c} (0x{c:02X})"),
            SafetyError::NotARead(c) => write!(f, "okuma komutu değil: {c} (0x{c:02X})"),
        }
    }
}

impl std::error::Error for SafetyError {}

/// Her modda yasak komutlar (0xFE salt-okuma modunda da engelli).
pub const BLOCKED: &[u8] = &[
    0, 1, 2, 44, 48, 49, 64, 65, 67, 68, 127, 172, 176, 177, 192, 193, 195, 196, 254,
];

pub fn check(cmd: u8, mode: SafetyMode) -> Result<(), SafetyError> {
    if BLOCKED.contains(&cmd) {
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
