//! Tuş matrisi kodlaması (G/Ç yok). 208 (GET) cevabı 16 giriş x 4 bayttır ve komut yankısı
//! taşımaz; 80 (SET) paketi tek girişi yazar. Kod anlamları orijinal sürücünün (2.1.94)
//! JS'inden alındı ve cihazda yalnızca varsayılan matrisin okunmasıyla doğrulandı
//! (docs/protocol.md "Tuş matrisi").

use crate::checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
use crate::cmd::{MOUSE_GET_KEYMATRIX, MOUSE_SET_KEYMATRIX};
use crate::decode::PROFILE_MAX;
use crate::encode::EncodeError;
use crate::packet::Packet;

/// Programın düzenlediği giriş sayısı (indeks 0..=5: sol, sağ, orta, ileri, geri, DPI tuşu).
/// 6–11 boş, 12–15 tekerlek girişleridir; arayüzde gösterilmez, yazılmaz.
pub const USER_KEYS: usize = 6;
/// Matristeki toplam giriş sayısı.
pub const MATRIX_LEN: usize = 16;
/// Sol tık kodu: hiçbir atamada kaybolmamalı.
pub const LEFT_CLICK: [u8; 4] = [1, 0, 0xF0, 0];

/// `build_set_key` hatası (kodlayıcı hatasıyla aynı tür).
pub type ProtoError = EncodeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiFn {
    Loop,
    Up,
    Down,
    /// Basılı tutulduğu sürece geçici DPI (sniper).
    Sniper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Disabled,
    Mouse(MouseButton),
    WheelUp,
    WheelDown,
    Dpi(DpiFn),
    /// Klavye: `modifier` bir değiştiricinin HID kodu (0 yok, 224 Ctrl, 225 Shift, 226 Alt,
    /// 227 Win), `key`/`key2` HID kullanım kodları.
    Key {
        modifier: u8,
        key: u8,
        key2: u8,
    },
    /// Tüketici (medya) kodu, u16 LE.
    Consumer(u16),
    /// Tanınmayan kod: olduğu gibi korunur.
    Raw([u8; 4]),
}

impl KeyAction {
    pub fn from_bytes(b: [u8; 4]) -> KeyAction {
        match b {
            [0, 0, 0, 0] => KeyAction::Disabled,
            [1, 0, 0xF0, 0] => KeyAction::Mouse(MouseButton::Left),
            [1, 0, 0xF1, 0] => KeyAction::Mouse(MouseButton::Right),
            [1, 0, 0xF2, 0] => KeyAction::Mouse(MouseButton::Middle),
            [1, 0, 0xF3, 0] => KeyAction::Mouse(MouseButton::Back),
            [1, 0, 0xF4, 0] => KeyAction::Mouse(MouseButton::Forward),
            [1, 0, 0xF5, 0x01] => KeyAction::WheelUp,
            [1, 0, 0xF5, 0xFF] => KeyAction::WheelDown,
            [20, 0, 0, 0] => KeyAction::Dpi(DpiFn::Loop),
            [20, 0, 1, 0] => KeyAction::Dpi(DpiFn::Up),
            [20, 0, 2, 0] => KeyAction::Dpi(DpiFn::Down),
            [20, 0, 4, 0] => KeyAction::Dpi(DpiFn::Sniper),
            [3, lo, hi, 0] => KeyAction::Consumer(u16::from_le_bytes([lo, hi])),
            [0, modifier @ (0 | 224..=227), key, key2] => KeyAction::Key {
                modifier,
                key,
                key2,
            },
            other => KeyAction::Raw(other),
        }
    }

    pub fn to_bytes(&self) -> [u8; 4] {
        match *self {
            KeyAction::Disabled => [0; 4],
            KeyAction::Mouse(MouseButton::Left) => [1, 0, 0xF0, 0],
            KeyAction::Mouse(MouseButton::Right) => [1, 0, 0xF1, 0],
            KeyAction::Mouse(MouseButton::Middle) => [1, 0, 0xF2, 0],
            KeyAction::Mouse(MouseButton::Back) => [1, 0, 0xF3, 0],
            KeyAction::Mouse(MouseButton::Forward) => [1, 0, 0xF4, 0],
            KeyAction::WheelUp => [1, 0, 0xF5, 0x01],
            KeyAction::WheelDown => [1, 0, 0xF5, 0xFF],
            KeyAction::Dpi(DpiFn::Loop) => [20, 0, 0, 0],
            KeyAction::Dpi(DpiFn::Up) => [20, 0, 1, 0],
            KeyAction::Dpi(DpiFn::Down) => [20, 0, 2, 0],
            KeyAction::Dpi(DpiFn::Sniper) => [20, 0, 4, 0],
            KeyAction::Key {
                modifier,
                key,
                key2,
            } => [0, modifier, key, key2],
            KeyAction::Consumer(c) => {
                let [lo, hi] = c.to_le_bytes();
                [3, lo, hi, 0]
            }
            KeyAction::Raw(b) => b,
        }
    }
}

/// 208 (GET_KEYMATRIX) isteği: `[1]` yuva, BIT7 sağlama. Cevap komut yankısı taşımaz.
pub fn build_get_keymatrix(slot: u8) -> Packet {
    let mut p = Packet::new(MOUSE_GET_KEYMATRIX);
    p.0[1] = slot;
    apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    p
}

/// 80 (SET_KEYMATRIX): `[1]` yuva, `[2]` giriş indeksi (0..=15), `[8..12]` kod, BIT7 sağlama.
/// Bir pakette bir tuş yazılır.
pub fn build_set_key(slot: u8, index: u8, code: [u8; 4]) -> Result<Packet, ProtoError> {
    if usize::from(index) >= MATRIX_LEN {
        return Err(EncodeError::OutOfRange("tuş indeksi"));
    }
    if slot > PROFILE_MAX {
        return Err(EncodeError::OutOfRange("profil"));
    }
    let mut p = Packet::new(MOUSE_SET_KEYMATRIX);
    p.0[1] = slot;
    p.0[2] = index;
    p.0[8..12].copy_from_slice(&code);
    apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    Ok(p)
}

/// 208 cevabından 16 girişi ayırır (cevap bayt 0'dan başlar).
pub fn matrix_entries(reply: &[u8; 64]) -> [[u8; 4]; MATRIX_LEN] {
    let mut out = [[0u8; 4]; MATRIX_LEN];
    for (i, e) in out.iter_mut().enumerate() {
        e.copy_from_slice(&reply[4 * i..4 * i + 4]);
    }
    out
}

/// 208 cevabı bir matrise benziyor mu? Yankısız cevapta geçerlilik röle hazır olmasına dayanır;
/// buna ek olarak bayat/yabancı tamponlar reddedilir: tümü sıfır; ilk baytı 0x80 ve üstü olan
/// (GET yankıları 128/133/143/209/210/211/212/224 ve `AA 55` / `FF FF` tamponları); 0. girişi
/// tanınmayan türde olan (ör. röle durumu `01 00 <pil> 01`: fare tuşu kodları 0xF0..=0xF9).
/// Makro, ateşleme ve yerleşik işlev türleri (`entry_kind_known`) gerçek matrislerde bulunabilir
/// ve geçerli sayılır.
pub fn matrix_plausible(reply: &[u8; 64]) -> bool {
    if reply[0] & 0x80 != 0 || reply.iter().all(|&b| b == 0) {
        return false;
    }
    entry_kind_known([reply[0], reply[1], reply[2], reply[3]])
}

/// Girişin türü (ilk bayt) orijinal sürücüde tanımlı mı? Tanımlı türler (JS): 0 klavye/devre
/// dışı, 1 fare, 2, 3 tüketici, 6, 8 yerleşik işlev, 9 makro, 10, 11 ateşleme, 13, 14, 18-22
/// (20 DPI). Fare türünde (1) `[1] = 0` ve kod 0xF0..=0xF9 olmalı. Bu bir YAZMA izni değildir
/// (bkz. `is_supported`): yalnızca matrisin gerçek bir matris olduğunu ya da yedeğin geri
/// yüklenebileceğini söyler.
pub fn entry_kind_known(code: [u8; 4]) -> bool {
    match code[0] {
        1 => code[1] == 0 && (0xF0..=0xF9).contains(&code[2]),
        0 | 2 | 3 | 6 | 8..=11 | 13 | 14 | 18..=22 => true,
        _ => false,
    }
}

/// Programın bir tuşa YAZABİLECEĞİ tür: `KeyAction`ın tanıdığı kodlar (tanınmayan `Raw` değil).
pub fn is_supported(code: [u8; 4]) -> bool {
    !matches!(KeyAction::from_bytes(code), KeyAction::Raw(_))
}

/// `"01 00 F0 00"` biçiminde (büyük harf, boşlukla ayrılmış) hex.
pub fn code_to_hex(code: [u8; 4]) -> String {
    format!(
        "{:02X} {:02X} {:02X} {:02X}",
        code[0], code[1], code[2], code[3]
    )
}

/// `code_to_hex` biçimini çözer: tam 4 bayt, her biri 1-2 onaltılık hane; aksi halde `None`.
pub fn parse_code_hex(s: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut n = 0;
    for tok in s.split_whitespace() {
        if tok.len() > 2 {
            return None;
        }
        *out.get_mut(n)? = u8::from_str_radix(tok, 16).ok()?;
        n += 1;
    }
    (n == 4).then_some(out)
}

impl std::fmt::Display for KeyAction {
    /// Keşif aracı ve arayüz için Türkçe ad.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyAction::Disabled => f.write_str("devre dışı"),
            KeyAction::Mouse(MouseButton::Left) => f.write_str("sol tık"),
            KeyAction::Mouse(MouseButton::Right) => f.write_str("sağ tık"),
            KeyAction::Mouse(MouseButton::Middle) => f.write_str("orta tık"),
            KeyAction::Mouse(MouseButton::Back) => f.write_str("geri"),
            KeyAction::Mouse(MouseButton::Forward) => f.write_str("ileri"),
            KeyAction::WheelUp => f.write_str("tekerlek yukarı"),
            KeyAction::WheelDown => f.write_str("tekerlek aşağı"),
            KeyAction::Dpi(DpiFn::Loop) => f.write_str("DPI döngüsü"),
            KeyAction::Dpi(DpiFn::Up) => f.write_str("DPI artır"),
            KeyAction::Dpi(DpiFn::Down) => f.write_str("DPI azalt"),
            KeyAction::Dpi(DpiFn::Sniper) => f.write_str("DPI geçici (sniper)"),
            KeyAction::Key {
                modifier,
                key,
                key2,
            } => write!(f, "klavye (değiştirici {modifier}, tuş {key}, {key2})"),
            KeyAction::Consumer(c) => write!(f, "medya (0x{c:X})"),
            KeyAction::Raw(b) => write!(f, "bilinmeyen ({})", code_to_hex(*b)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::{check, SafetyMode};

    #[test]
    fn keyaction_roundtrip_all_variants() {
        let all = [
            KeyAction::Disabled,
            KeyAction::Mouse(MouseButton::Left),
            KeyAction::Mouse(MouseButton::Right),
            KeyAction::Mouse(MouseButton::Middle),
            KeyAction::Mouse(MouseButton::Back),
            KeyAction::Mouse(MouseButton::Forward),
            KeyAction::WheelUp,
            KeyAction::WheelDown,
            KeyAction::Dpi(DpiFn::Loop),
            KeyAction::Dpi(DpiFn::Up),
            KeyAction::Dpi(DpiFn::Down),
            KeyAction::Dpi(DpiFn::Sniper),
            KeyAction::Key {
                modifier: 227,
                key: 8,
                key2: 0,
            },
            KeyAction::Key {
                modifier: 0,
                key: 4,
                key2: 5,
            },
            KeyAction::Consumer(205),
            KeyAction::Consumer(0x221),
            KeyAction::Raw([9, 1, 2, 3]),
        ];
        for a in all {
            assert_eq!(KeyAction::from_bytes(a.to_bytes()), a, "{a:?}");
        }
        // Bayt düzeyinde de kayıpsız: hiçbir 4 baytlık kod gidiş-dönüşte değişmez.
        for b0 in 0..=255u8 {
            for b1 in [0u8, 1, 3, 224, 227, 255] {
                for b2 in 0..=255u8 {
                    for b3 in [0u8, 1, 255, 7] {
                        let b = [b0, b1, b2, b3];
                        assert_eq!(KeyAction::from_bytes(b).to_bytes(), b, "{b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn default_matrix_decodes_to_expected_names() {
        let codes: [[u8; 4]; 6] = [
            [1, 0, 0xF0, 0],
            [1, 0, 0xF1, 0],
            [1, 0, 0xF2, 0],
            [1, 0, 0xF4, 0],
            [1, 0, 0xF3, 0],
            [0x14, 0, 0, 0],
        ];
        let want = [
            KeyAction::Mouse(MouseButton::Left),
            KeyAction::Mouse(MouseButton::Right),
            KeyAction::Mouse(MouseButton::Middle),
            KeyAction::Mouse(MouseButton::Forward),
            KeyAction::Mouse(MouseButton::Back),
            KeyAction::Dpi(DpiFn::Loop),
        ];
        for (c, w) in codes.iter().zip(want) {
            assert_eq!(KeyAction::from_bytes(*c), w);
        }
        assert_eq!(KeyAction::from_bytes([0; 4]), KeyAction::Disabled);
        assert_eq!(KeyAction::from_bytes([1, 0, 0xF5, 1]), KeyAction::WheelUp);
        assert_eq!(
            KeyAction::from_bytes([1, 0, 0xF5, 0xFF]),
            KeyAction::WheelDown
        );
        // Win+E.
        assert_eq!(
            KeyAction::from_bytes([0, 227, 8, 0]),
            KeyAction::Key {
                modifier: 227,
                key: 8,
                key2: 0
            }
        );
        assert_eq!(
            KeyAction::from_bytes([3, 205, 0, 0]),
            KeyAction::Consumer(205)
        );
        assert_eq!(
            KeyAction::from_bytes([3, 0x21, 0x02, 0]),
            KeyAction::Consumer(0x221)
        );
    }

    #[test]
    fn unknown_code_is_raw() {
        // Makro, yerleşik profil işlevi, tanınmayan fare tuşu, tanınmayan DPI işlevi,
        // bilinmeyen değiştirici.
        for b in [
            [9u8, 1, 2, 3],
            [8, 0, 1, 0],
            [1, 0, 0xF6, 0],
            [1, 0, 0xF0, 1],
            [20, 0, 3, 0],
            [0, 7, 4, 0],
            [11, 0, 0, 0],
        ] {
            assert_eq!(KeyAction::from_bytes(b), KeyAction::Raw(b), "{b:?}");
        }
    }

    #[test]
    fn set_key_packet_layout() {
        let p = build_set_key(1, 3, [1, 0, 0xF3, 0]).unwrap();
        assert_eq!(p.0[0], 0x50);
        assert_eq!(p.0[1], 1);
        assert_eq!(p.0[2], 3);
        assert_eq!(&p.0[8..12], &[1, 0, 0xF3, 0]);
        let sum = p.0[..7].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(p.0[7], 0xFF - sum);
        assert!(p.0[12..].iter().all(|&b| b == 0));
        let g = build_get_keymatrix(1);
        assert_eq!(g.0[0], 0xD0);
        assert_eq!(g.0[1], 1);
        let sum = g.0[..7].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(g.0[7], 0xFF - sum);
    }

    #[test]
    fn set_key_index_out_of_range() {
        assert!(build_set_key(0, 15, [0; 4]).is_ok());
        assert!(build_set_key(0, 16, [0; 4]).is_err());
        assert!(build_set_key(0, 255, [0; 4]).is_err());
    }

    #[test]
    fn supported_codes_are_only_recognised_actions() {
        for ok in [
            [0u8, 0, 0, 0],
            [1, 0, 0xF3, 0],
            [0x14, 0, 4, 0],
            [3, 205, 0, 0],
            [0, 227, 8, 0],
        ] {
            assert!(is_supported(ok), "{ok:?}");
        }
        for bad in [
            [9u8, 1, 0, 0],
            [11, 0, 0, 0],
            [8, 0, 1, 0],
            [7, 0, 0, 0],
            [1, 0, 0xF9, 1],
            [0, 7, 4, 0],
        ] {
            assert!(!is_supported(bad), "{bad:?}");
        }
        assert!(entry_kind_known([9, 1, 0, 0]) && !entry_kind_known([7, 0, 0, 0]));
    }

    #[test]
    fn set_key_slot_out_of_range() {
        assert!(build_set_key(7, 3, [0; 4]).is_ok());
        for slot in [8u8, 9, 255] {
            assert!(build_set_key(slot, 3, [0; 4]).is_err(), "{slot}");
        }
    }

    #[test]
    fn keymatrix_write_allowed_and_blocklist_untouched() {
        use crate::safety::{BLOCKED, WRITE_ALLOWED};
        assert!(WRITE_ALLOWED.contains(&80));
        assert!(check(80, SafetyMode::Write).is_ok());
        assert!(check(80, SafetyMode::ReadOnly).is_err());
        assert!(check(208, SafetyMode::ReadOnly).is_ok());
        // Komşu SET'ler (Fn matrisi, ekran resmi) hâlâ yazılamaz; yasak liste aynı.
        for c in [81u8, 82, 9, 10, 11] {
            assert!(check(c, SafetyMode::Write).is_err(), "{c}");
        }
        assert_eq!(
            BLOCKED,
            &[0u8, 1, 2, 44, 48, 49, 64, 65, 67, 68, 127, 172, 176, 177, 192, 193, 195, 196, 254]
        );
        assert!(!BLOCKED.contains(&80));
    }

    #[test]
    fn hex_helpers_roundtrip() {
        assert_eq!(code_to_hex([1, 0, 0xF0, 0]), "01 00 F0 00");
        assert_eq!(parse_code_hex("01 00 F0 00"), Some([1, 0, 0xF0, 0]));
        assert_eq!(parse_code_hex("01 00 f4 0"), Some([1, 0, 0xF4, 0]));
        for bad in [
            "",
            "01 00 F0",
            "01 00 F0 00 00",
            "01 00 F0 ZZ",
            "01 00 F0 100",
        ] {
            assert_eq!(parse_code_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn matrix_plausibility() {
        let mut r = [0u8; 64];
        assert!(!matrix_plausible(&r), "tümü sıfır geçersiz");
        r[..4].copy_from_slice(&[1, 0, 0xF0, 0]);
        assert!(matrix_plausible(&r));
        for echo in [0xD3u8, 0xD4, 0x80, 0x8F, 0xD0, 0x85, 0xD2, 0xE0, 0xAA, 0xFF] {
            let mut e = r;
            e[0] = echo;
            assert!(!matrix_plausible(&e), "{echo:02X}");
        }
        // Röle durumu (F7) `01 00 <pil> 01 ..`: 0. girişi fare tuşu kodu değil.
        let mut f7 = [0u8; 64];
        f7[..8].copy_from_slice(&[1, 0, 0x5B, 1, 0, 1, 2, 0]);
        assert!(!matrix_plausible(&f7));
        // 209 (`FF FF ..`) ve 253 (`AA 55 ..`) tamponları.
        assert!(!matrix_plausible(&[0xFF; 64]));
        let mut aa = [0u8; 64];
        aa[..4].copy_from_slice(&[0xAA, 0x55, 1, 0]);
        assert!(!matrix_plausible(&aa));
        // Makro (9), ateşleme (11) ve yerleşik işlev (8) ile başlayan gerçek matrisler geçer.
        for kind in [8u8, 9, 11] {
            let mut m = r;
            m[..4].copy_from_slice(&[kind, 1, 0, 0]);
            assert!(matrix_plausible(&m), "{kind}");
        }
        // Tanınmayan tür (ör. 7) reddedilir.
        let mut seven = r;
        seven[..4].copy_from_slice(&[7, 1, 0, 0]);
        assert!(!matrix_plausible(&seven));
        // Devre dışı / tüketici / DPI ile başlayan gerçek matrisler geçer.
        for first in [
            [0u8, 0, 0, 0],
            [3, 205, 0, 0],
            [0x14, 0, 0, 0],
            [1, 0, 0xF1, 0],
        ] {
            let mut m = r;
            m[..4].copy_from_slice(&first);
            m[4..8].copy_from_slice(&[1, 0, 0xF1, 0]);
            assert!(matrix_plausible(&m), "{first:?}");
        }
    }

    #[test]
    fn matrix_entries_splits_reply() {
        let mut r = [0u8; 64];
        r[..4].copy_from_slice(&[1, 0, 0xF0, 0]);
        r[60..].copy_from_slice(&[1, 0, 0xF5, 0xFF]);
        let e = matrix_entries(&r);
        assert_eq!(e[0], [1, 0, 0xF0, 0]);
        assert_eq!(e[15], [1, 0, 0xF5, 0xFF]);
        assert_eq!(e[1], [0; 4]);
    }
}
