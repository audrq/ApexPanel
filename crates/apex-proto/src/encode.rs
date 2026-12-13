//! SET paketi kodlayıcıları (G/Ç yok). Paket düzenleri orijinal sürücünün (2.1.94)
//! `setMouseOption0/1` ve `setCurrentProfile` işlevlerinden alınmıştır. Üç paket de BIT7
//! sağlamalıdır ve fareye alıcı rölesiyle gider; gönderim `SafetyMode::Write` ile yapılır.

use crate::checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
use crate::cmd::{MOUSE_SET_OPTIONPARAM0, MOUSE_SET_OPTIONPARAM1, SET_PROFILE};
use crate::decode::{
    decode_dpi, decode_options0, DecodeError, DEBOUNCE_MAX, LIFT_MAX, PROFILE_MAX,
    SENSITIVITY_RANGE,
};
use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// DPI 50..=42000 aralığında ve 50'nin katı olmalı.
    DpiOutOfRange(u32),
    /// Kademe sayısı cihazın üst sınırını (en çok 8) aşıyor.
    TooManyStages,
    /// Etkin kademe, kademe sayısından küçük olmalı (boş liste de buraya düşer).
    ActiveOutOfRange,
    /// Alan değeri izin verilen aralıkta değil (ad alanı söyler).
    OutOfRange(&'static str),
    /// Dayanak GET cevabı geçersiz; SET onun üstüne kurulamaz.
    BadReply(DecodeError),
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EncodeError::DpiOutOfRange(v) => write!(
                f,
                "DPI değeri geçersiz: {v} (50..=42000 ve 50'nin katı olmalı)"
            ),
            EncodeError::TooManyStages => f.write_str("kademe sayısı cihazın üst sınırını aşıyor"),
            EncodeError::ActiveOutOfRange => {
                f.write_str("etkin kademe, kademe sayısından küçük olmalı")
            }
            EncodeError::OutOfRange(what) => write!(f, "değer aralık dışı: {what}"),
            EncodeError::BadReply(e) => write!(f, "dayanak GET cevabı geçersiz: {e}"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// Tarama hızı (Hz) -> cihaz kodu; bilinmeyen hız için `None`.
pub fn rate_code(hz: u32) -> Option<u8> {
    match hz {
        8000 => Some(0x81),
        4000 => Some(0x82),
        2000 => Some(0x84),
        1000 => Some(1),
        500 => Some(2),
        250 => Some(4),
        125 => Some(8),
        _ => None,
    }
}

/// 83 (MOUSE_SET_OPTIONPARAM0) için değişiklikler; `None` alan değişmez.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options0Change {
    /// Bilinmeyen hız `OutOfRange("tarama hızı")` hatasıdır.
    pub report_rate_hz: Option<u32>,
    pub debounce_ms: Option<u8>,
    pub lift_cutoff: Option<u8>,
    pub angle_snap: Option<bool>,
    pub x_sensitivity: Option<u8>,
    pub y_sensitivity: Option<u8>,
}

/// 84 (MOUSE_SET_OPTIONPARAM1) için değişiklikler; `None` alan değişmez.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options1Change {
    pub active_stage: Option<u8>,
    pub stages: Option<Vec<u32>>,
}

fn finish(mut p: Packet) -> Packet {
    apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    p
}

/// GET (211) cevabından SET 83 paketini kurar. Önce dayanak cevap `decode_options0` ile
/// doğrulanır (bayat tampon ya da başka komut cevabı üstüne SET kurulmaz). Orijinal sürücü gibi
/// yalnızca bilinen alanları (`[8..11]`, `[12..17]`, `[24..48]`, `[50..61]`) cevaptan kopyalar,
/// gerisi 0'dır; sonra değişiklikler uygulanır. Alan değerleri çözücüyle aynı aralıklarda olmalı.
pub fn set_options0(get_reply: &[u8; 64], ch: &Options0Change) -> Result<Packet, EncodeError> {
    decode_options0(get_reply).map_err(EncodeError::BadReply)?;
    let code = match ch.report_rate_hz {
        Some(hz) => Some(rate_code(hz).ok_or(EncodeError::OutOfRange("tarama hızı"))?),
        None => None,
    };
    if ch.debounce_ms.is_some_and(|v| v > DEBOUNCE_MAX) {
        return Err(EncodeError::OutOfRange("debounce"));
    }
    if [ch.x_sensitivity, ch.y_sensitivity]
        .into_iter()
        .flatten()
        .any(|v| !SENSITIVITY_RANGE.contains(&v))
    {
        return Err(EncodeError::OutOfRange("x/y hassasiyeti"));
    }
    if ch.lift_cutoff.is_some_and(|v| v > LIFT_MAX) {
        return Err(EncodeError::OutOfRange("kaldırma mesafesi"));
    }
    let mut p = Packet::new(MOUSE_SET_OPTIONPARAM0);
    for (a, b) in [(8, 11), (12, 17), (24, 48), (50, 61)] {
        p.0[a..b].copy_from_slice(&get_reply[a..b]);
    }
    if let Some(code) = code {
        p.0[9] = code;
    }
    if let Some(v) = ch.debounce_ms {
        p.0[10] = v;
    }
    if let Some(v) = ch.x_sensitivity {
        p.0[50] = v;
    }
    if let Some(v) = ch.y_sensitivity {
        p.0[51] = v;
    }
    if let Some(v) = ch.lift_cutoff {
        p.0[52] = v;
    }
    if let Some(v) = ch.angle_snap {
        p.0[53] = u8::from(v);
    }
    Ok(finish(p))
}

/// GET (212) cevabından SET 84 paketini kurar. Profil, kademe üst sınırı ve kademe renkleri
/// cevaptan gelir. Kademe listesi verilmezse X/Y DPI bölgeleri cevaptan olduğu gibi kopyalanır;
/// verilirse ikisine de aynı liste yazılır, kullanılmayanlar 0 kalır.
pub fn set_options1(get_reply: &[u8; 64], ch: &Options1Change) -> Result<Packet, EncodeError> {
    let current = decode_dpi(get_reply).map_err(EncodeError::BadReply)?;
    if get_reply[1] > PROFILE_MAX {
        return Err(EncodeError::OutOfRange("profil"));
    }
    let stages = ch.stages.as_deref().unwrap_or(&current.stages);
    let active = ch.active_stage.unwrap_or(current.active);
    // `[3]` etkin yuvanın kademe sayısıdır (yuvadan yuvaya değişir: gerçek cihazda yuva 0'da 8,
    // yuva 1'de 6 görüldü); liste verilirse yeni uzunluk yazılır, üst sınır 8.
    if stages.len() > 8 {
        return Err(EncodeError::TooManyStages);
    }
    if let Some(&bad) = stages
        .iter()
        .find(|&&v| !(50..=42000).contains(&v) || v % 50 != 0)
    {
        return Err(EncodeError::DpiOutOfRange(bad));
    }
    if usize::from(active) >= stages.len() {
        return Err(EncodeError::ActiveOutOfRange);
    }
    let mut p = Packet::new(MOUSE_SET_OPTIONPARAM1);
    p.0[1] = get_reply[1];
    p.0[2] = active;
    p.0[3] = if ch.stages.is_some() {
        stages.len() as u8
    } else {
        get_reply[3]
    };
    if ch.stages.is_some() {
        for (i, &v) in stages.iter().enumerate() {
            // 42000 < 65536: sığar.
            let b = (v as u16).to_le_bytes();
            p.0[8 + 2 * i..10 + 2 * i].copy_from_slice(&b);
            p.0[24 + 2 * i..26 + 2 * i].copy_from_slice(&b);
        }
    } else {
        p.0[8..40].copy_from_slice(&get_reply[8..40]);
    }
    p.0[40..64].copy_from_slice(&get_reply[40..64]);
    Ok(finish(p))
}

/// 5 (SET_PROFILE): `[1]` = slot.
pub fn set_profile(slot: u8) -> Result<Packet, EncodeError> {
    if slot > PROFILE_MAX {
        return Err(EncodeError::OutOfRange("profil"));
    }
    let mut p = Packet::new(SET_PROFILE);
    p.0[1] = slot;
    Ok(finish(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::fixtures::{real_211, real_212};
    use crate::safety::{check, SafetyMode};

    fn bit7(p: &Packet) -> u8 {
        let mut q = *p;
        q.0[7] = 0;
        apply_checksum(&mut q, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
        q.0[7]
    }

    #[test]
    fn options0_unchanged_roundtrip() {
        let mut r = real_211();
        // Kopyalanmaması gereken baytlar cevapta dolu olsa da pakette 0 kalmalı.
        for i in (1..7).chain([11]).chain(17..24).chain(48..50).chain(61..64) {
            r[i] = 0xEE;
        }
        let p = set_options0(&r, &Options0Change::default()).unwrap();
        assert_eq!(p.0[0], 83);
        assert_eq!(p.0[1..7], [0; 6]);
        assert_eq!(p.0[7], bit7(&p));
        assert_eq!(p.0[7], 0xFF - 83);
        for i in (8..11).chain(12..17).chain(24..48).chain(50..61) {
            assert_eq!(p.0[i], r[i], "[{i}]");
        }
        assert_eq!(p.0[11], 0);
        for i in (17..24).chain(48..50).chain(61..64) {
            assert_eq!(p.0[i], 0, "[{i}]");
        }
        assert_eq!(p.0[9], 0x82);
        assert_eq!(p.0[10], 4);
    }

    #[test]
    fn options0_sets_rate_and_debounce() {
        let r = real_211();
        let p = set_options0(
            &r,
            &Options0Change {
                report_rate_hz: Some(1000),
                debounce_ms: Some(8),
                lift_cutoff: Some(2),
                angle_snap: Some(false),
                x_sensitivity: Some(50),
                y_sensitivity: Some(60),
            },
        )
        .unwrap();
        assert_eq!((p.0[9], p.0[10]), (1, 8));
        assert_eq!((p.0[50], p.0[51], p.0[52], p.0[53]), (50, 60, 2, 0));
        assert_eq!(p.0[7], bit7(&p));
        // Bilinmeyen hız ve aralık dışı alanlar hatadır.
        let bad = |ch: Options0Change, what: &'static str| {
            assert_eq!(set_options0(&r, &ch), Err(EncodeError::OutOfRange(what)));
        };
        bad(
            Options0Change {
                report_rate_hz: Some(3000),
                ..Default::default()
            },
            "tarama hızı",
        );
        bad(
            Options0Change {
                debounce_ms: Some(51),
                ..Default::default()
            },
            "debounce",
        );
        for (x, y) in [
            (Some(0), None),
            (Some(201), None),
            (None, Some(0)),
            (None, Some(201)),
        ] {
            bad(
                Options0Change {
                    x_sensitivity: x,
                    y_sensitivity: y,
                    ..Default::default()
                },
                "x/y hassasiyeti",
            );
        }
        bad(
            Options0Change {
                lift_cutoff: Some(11),
                ..Default::default()
            },
            "kaldırma mesafesi",
        );
        // Sınırlar geçerli.
        assert!(set_options0(
            &r,
            &Options0Change {
                debounce_ms: Some(50),
                x_sensitivity: Some(200),
                y_sensitivity: Some(1),
                lift_cutoff: Some(10),
                ..Default::default()
            }
        )
        .is_ok());
    }

    #[test]
    fn options0_rejects_bad_reply() {
        // 212 cevabı ve bayat/boş tampon dayanak olamaz.
        for bad in [real_212(), [0u8; 64], {
            let mut r = real_211();
            r[9] = 0x55;
            r
        }] {
            assert!(matches!(
                set_options0(&bad, &Options0Change::default()),
                Err(EncodeError::BadReply(_))
            ));
        }
    }

    #[test]
    fn rate_codes_match_decoder() {
        for hz in [8000u32, 4000, 2000, 1000, 500, 250, 125] {
            let code = rate_code(hz).unwrap();
            assert_eq!(crate::decode::rate_hz(code), Some(hz));
        }
        assert_eq!(rate_code(3000), None);
        assert_eq!(rate_code(0), None);
    }

    #[test]
    fn options1_unchanged_roundtrip() {
        let mut r = real_212();
        r[4..7].fill(0xEE);
        let p = set_options1(&r, &Options1Change::default()).unwrap();
        assert_eq!(p.0[0], 84);
        assert_eq!(p.0[1..4], r[1..4]);
        assert_eq!(p.0[4..7], [0; 3]);
        assert_eq!(p.0[7], bit7(&p));
        assert_eq!(p.0[8..64], r[8..64]);
    }

    #[test]
    fn options1_sets_stages_x_and_y() {
        let r = real_212();
        let p = set_options1(
            &r,
            &Options1Change {
                active_stage: Some(2),
                stages: Some(vec![400, 800, 1600]),
            },
        )
        .unwrap();
        assert_eq!(p.0[2], 2);
        assert_eq!(p.0[3], 3);
        let want = [0x90, 0x01, 0x20, 0x03, 0x40, 0x06];
        assert_eq!(p.0[8..14], want);
        assert_eq!(p.0[24..30], want);
        assert_eq!(p.0[14..24], [0; 10]);
        assert_eq!(p.0[30..40], [0; 10]);
        assert_eq!(p.0[40..64], r[40..64]);
        assert_eq!(p.0[7], bit7(&p));
        // Yalnızca etkin kademe değişirse DPI bölgeleri aynı kalır.
        let p = set_options1(
            &r,
            &Options1Change {
                active_stage: Some(3),
                stages: None,
            },
        )
        .unwrap();
        assert_eq!(p.0[2], 3);
        assert_eq!(p.0[8..40], r[8..40]);
    }

    #[test]
    fn options1_rejects_bad_values() {
        let r = real_212();
        let with = |stages: Vec<u32>, active: Option<u8>| {
            set_options1(
                &r,
                &Options1Change {
                    active_stage: active,
                    stages: Some(stages),
                },
            )
        };
        assert_eq!(
            with(vec![400, 42050], Some(0)),
            Err(EncodeError::DpiOutOfRange(42050))
        );
        assert_eq!(with(vec![75], Some(0)), Err(EncodeError::DpiOutOfRange(75)));
        assert_eq!(with(vec![400; 9], Some(0)), Err(EncodeError::TooManyStages));
        assert_eq!(with(vec![], Some(0)), Err(EncodeError::ActiveOutOfRange));
        assert_eq!(
            with(vec![400, 800], Some(2)),
            Err(EncodeError::ActiveOutOfRange)
        );
        // Etkin kademe verilmezse mevcut etkin (1) yeni listeye sığmalı.
        assert_eq!(with(vec![400], None), Err(EncodeError::ActiveOutOfRange));
        // Yeni liste verilince `[3]` listenin uzunluğu olur (cevaptaki değer 2 olsa da).
        let mut small = real_212();
        small[3] = 2;
        small[12..24].fill(0);
        small[28..40].fill(0);
        small[2] = 0;
        let p = set_options1(
            &small,
            &Options1Change {
                active_stage: Some(0),
                stages: Some(vec![400, 800, 1600]),
            },
        )
        .unwrap();
        assert_eq!(p.0[3], 3);
        // Profil baytı 7'yi aşan dayanak cevap.
        let mut badp = real_212();
        badp[1] = 8;
        assert_eq!(
            set_options1(&badp, &Options1Change::default()),
            Err(EncodeError::OutOfRange("profil"))
        );
        // Geçersiz dayanak cevap.
        let mut bad = real_212();
        bad[0] = 0xD3;
        assert!(matches!(
            set_options1(&bad, &Options1Change::default()),
            Err(EncodeError::BadReply(_))
        ));
    }

    #[test]
    fn set_profile_packet() {
        let p = set_profile(1).unwrap();
        assert_eq!(set_profile(8), Err(EncodeError::OutOfRange("profil")));
        assert!(set_profile(7).is_ok());
        assert_eq!((p.0[0], p.0[1]), (5, 1));
        assert_eq!(p.0[7], bit7(&p));
        assert_eq!(p.0[2..7], [0; 5]);
        assert_eq!(p.0[8..], [0; 56]);
    }

    #[test]
    fn encoded_commands_pass_write_mode() {
        let a = set_options0(&real_211(), &Options0Change::default()).unwrap();
        let b = set_options1(&real_212(), &Options1Change::default()).unwrap();
        let c = set_profile(0).unwrap();
        for p in [a, b, c] {
            assert!(check(p.cmd(), SafetyMode::Write).is_ok(), "{}", p.cmd());
            assert!(check(p.cmd(), SafetyMode::ReadOnly).is_err());
        }
    }
}
