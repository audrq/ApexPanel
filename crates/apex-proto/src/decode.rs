//! Cevap ve bildirim çözücüleri (G/Ç yok). Biçimler gerçek cihazda doğrulanmıştır.

use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Cevap beklenen başlıkla başlamıyor.
    BadHeader { expected: [u8; 2], got: [u8; 2] },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::BadHeader { expected, got } => write!(
                f,
                "beklenmeyen başlık: beklenen {:02X} {:02X}, gelen {:02X} {:02X}",
                expected[0], expected[1], got[0], got[1]
            ),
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
}
