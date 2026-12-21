//! Stand ekranı (128×128) ve saat paketleri (docs/protocol.md "Stand ekranı"). Paketler alıcının
//! kendisine gider (röle yok); hepsi BIT7 sağlamalıdır.

use crate::checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
use crate::cmd::{GETTFTLCDDATA, GET_FLASHCHIPERASSE, SETTFTLCDDATA, SET_OLEDCLOCK};
use crate::packet::Packet;
use std::fmt;

pub const SCREEN_W: u16 = 128;
pub const SCREEN_H: u16 = 128;
/// Bir veri paketinin taşıdığı en çok bayt.
pub const CHUNK: usize = 56;
/// 37 paketleri arasındaki en az bekleme (ms). Alıcı cevap vermez; hızlı gelen paketleri
/// sessizce kaçırır. Cihazda (2026-12-14, `screen-tune`): 1 ms'de görüntü parçalandı, 2 ms en
/// küçük düzgün değerdi; 3 ms bir adımlık pay bırakır (GIF gibi uzun aktarımlar tek karelik
/// sınamadan daha çok paket gönderir). Bu sabit eski kullanıcılar için durur; ApexPanel
/// yüklemesi aşağıdaki başlangıç/bitiş hedefli tempoyu kullanır.
pub const CHUNK_GAP_MS: u64 = 3;
/// 37 paketlerinin başlangıçları arası hedef (µs). 2026-12-21 ölçümü: ort. 3,477 ms.
pub const CHUNK_START_US: u64 = 3_000;
/// Bir 37 paketinin gönderimi bittikten sonra en az bekleme (µs).
pub const CHUNK_END_US: u64 = 2_000;
/// Kalan bekleme bu sürenin altındaysa uyku yerine kısa spin (µs).
pub const CHUNK_SPIN_US: u64 = 300;
/// Tek resim katmanı sayısı.
pub const LAYERS: u8 = 5;
pub const MAX_FRAMES: u8 = 194;
pub const PREPARE_CMD: u8 = GETTFTLCDDATA;
pub const DATA_CMD: u8 = SETTFTLCDDATA;
pub const CLOCK_CMD: u8 = SET_OLEDCLOCK;

const RGB_LEN: usize = SCREEN_W as usize * SCREEN_H as usize * 3;

/// Ekran içindeki dikdörtgen; `right`/`bottom` hariç.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

impl Rect {
    pub const FULL: Rect = Rect {
        left: 0,
        top: 0,
        right: SCREEN_W,
        bottom: SCREEN_H,
    };

    fn valid(&self) -> bool {
        self.left < self.right
            && self.right <= SCREEN_W
            && self.top < self.bottom
            && self.bottom <= SCREEN_H
    }

    /// Dikdörtgenin RGB565 veri uzunluğu (yalnızca geçerli dikdörtgende çağrılır).
    fn data_len(&self) -> usize {
        usize::from(self.right - self.left) * usize::from(self.bottom - self.top) * 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub index: u8,
    pub count: u8,
    pub delay_ms: u8,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenError {
    Rect,
    Index,
    Count,
    Length,
    Time,
}

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ScreenError::Rect => "geçersiz ekran dikdörtgeni",
            ScreenError::Index => "geçersiz katman ya da kare sırası",
            ScreenError::Count => "geçersiz kare sayısı",
            ScreenError::Length => "görüntü verisinin uzunluğu uyuşmuyor",
            ScreenError::Time => "geçersiz tarih ya da saat",
        })
    }
}

impl std::error::Error for ScreenError {}

/// Takvim ve saat alanları geçerli mi? Yıl aralığı çağıranın işidir.
pub(crate) fn valid_time(t: &ClockTime) -> bool {
    let leap =
        t.year.is_multiple_of(4) && (!t.year.is_multiple_of(100) || t.year.is_multiple_of(400));
    let days = match t.month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u8::from(leap),
        _ => return false,
    };
    (1..=days).contains(&t.day) && t.hour < 24 && t.minute < 60 && t.second < 60
}

/// `count == 1`: `index` katman; `count > 1` (GIF): `index` kare sırası.
pub(crate) fn valid_frame(index: u8, count: u8) -> bool {
    match count {
        1 => index < LAYERS,
        2..=MAX_FRAMES => index < count,
        _ => false,
    }
}

/// `rgb` (128*128*3) içinde siyah olmayan piksellerin kutusu; tamamen siyahsa tam ekran.
pub fn content_rect(rgb: &[u8]) -> Rect {
    let (w, h) = (usize::from(SCREEN_W), usize::from(SCREEN_H));
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for (i, px) in rgb.as_chunks::<3>().0.iter().take(w * h).enumerate() {
        if *px != [0, 0, 0] {
            let (x, y) = (i % w, i / w);
            l = l.min(x);
            t = t.min(y);
            r = r.max(x + 1);
            b = b.max(y + 1);
        }
    }
    if r == 0 {
        return Rect::FULL;
    }
    Rect {
        left: l as u16,
        top: t as u16,
        right: r as u16,
        bottom: b as u16,
    }
}

/// RGB565 büyük-endian, SÜTUN öncelikli (x dış, y iç). Geçersiz girişte boş döner
/// (`data_packets` bunu `Length` olarak reddeder).
pub fn encode_pixels(rgb: &[u8], rect: Rect) -> Vec<u8> {
    if rgb.len() != RGB_LEN || !rect.valid() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(rect.data_len());
    for x in rect.left..rect.right {
        for y in rect.top..rect.bottom {
            let i = (usize::from(y) * usize::from(SCREEN_W) + usize::from(x)) * 3;
            let v = (u16::from(rgb[i] >> 3) << 11)
                | (u16::from(rgb[i + 1] >> 2) << 5)
                | u16::from(rgb[i + 2] >> 3);
            out.extend_from_slice(&v.to_be_bytes());
        }
    }
    out
}

fn check_header(h: &FrameHeader) -> Result<(), ScreenError> {
    if h.count == 0 || h.count > MAX_FRAMES {
        return Err(ScreenError::Count);
    }
    if !valid_frame(h.index, h.count) {
        return Err(ScreenError::Index);
    }
    if !h.rect.valid() {
        return Err(ScreenError::Rect);
    }
    Ok(())
}

/// Alıcının "ekranı temizle" komutu. Orijinalin `dangle` sınıfı 172 gönderir (172 öteki ailede
/// GET_FLASHCHIPERASSE adını taşır; 44 bu standda cevap vermedi).
const DONGLE_ERASE: u8 = GET_FLASHCHIPERASSE;

/// Ekran belleğini tümüyle siler; yükün tamamı sıfır. Yalnızca `safety::check_erase`ten geçer.
pub fn erase_packet() -> Packet {
    finish(Packet::new(DONGLE_ERASE))
}

/// Silme cevabı başarılı mı: `172 170 170 85 85`.
pub fn erase_ok(resp: &[u8; 64]) -> bool {
    resp[..5] == [DONGLE_ERASE, 170, 170, 85, 85]
}

fn finish(mut p: Packet) -> Packet {
    apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
    p
}

fn header_packet(cmd: u8, h: &FrameHeader) -> Packet {
    let mut p = Packet::new(cmd);
    p.0[1] = h.index;
    p.0[2] = h.count;
    p.0[3] = h.delay_ms;
    p
}

/// 165: ilk kareden önce gönderilen hazırlık paketi.
pub fn prepare_packet(h: &FrameHeader) -> Result<Packet, ScreenError> {
    check_header(h)?;
    let len = (h.rect.data_len() as u32).to_le_bytes();
    let r = [h.rect.left, h.rect.top, h.rect.right, h.rect.bottom].map(u16::to_le_bytes);
    let mut p = header_packet(PREPARE_CMD, h);
    p.0[4..6].copy_from_slice(&len[..2]);
    p.0[16..18].copy_from_slice(&len[2..]);
    for (i, [lo, hi]) in r.into_iter().enumerate() {
        p.0[8 + i] = lo;
        p.0[12 + i] = hi;
    }
    Ok(finish(p))
}

/// 37: bir karenin verisi, `CHUNK` baytlık paketler halinde.
pub fn data_packets(h: &FrameHeader, data: &[u8]) -> Result<Vec<Packet>, ScreenError> {
    check_header(h)?;
    if data.len() != h.rect.data_len() {
        return Err(ScreenError::Length);
    }
    Ok(data
        .chunks(CHUNK)
        .enumerate()
        .map(|(seq, c)| {
            let mut p = header_packet(DATA_CMD, h);
            p.0[4..6].copy_from_slice(&(seq as u16).to_le_bytes());
            p.0[6] = c.len() as u8;
            p.0[8..8 + c.len()].copy_from_slice(c);
            finish(p)
        })
        .collect())
}

/// 165 cevabı: komut yankısı ve hazır bayrağı.
pub fn prepare_ready(resp: &[u8; 64]) -> bool {
    resp[0] == PREPARE_CMD && resp[1] == 1
}

/// 40: standın saatini ayarlar.
pub fn clock_packet(t: &ClockTime) -> Result<Packet, ScreenError> {
    if !(2020..=2099).contains(&t.year) || !valid_time(t) {
        return Err(ScreenError::Time);
    }
    let mut p = Packet::new(CLOCK_CMD);
    p.0[8..10].copy_from_slice(&t.year.to_be_bytes());
    p.0[10..15].copy_from_slice(&[t.month, t.day, t.hour, t.minute, t.second]);
    Ok(finish(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: 128,
            bottom: 128,
        }
    }

    fn head(index: u8, count: u8, rect: Rect) -> FrameHeader {
        FrameHeader {
            index,
            count,
            delay_ms: 0,
            rect,
        }
    }

    #[test]
    fn clock_matches_capture() {
        let t = ClockTime {
            year: 2026,
            month: 12,
            day: 13,
            hour: 17,
            minute: 56,
            second: 23,
        };
        let p = clock_packet(&t).unwrap();
        let want = [
            0x28, 0, 0, 0, 0, 0, 0, 0xD7, 0x07, 0xEA, 0x0C, 0x0D, 0x11, 0x38, 0x17,
        ];
        assert_eq!(&p.0[..15], &want);
        assert!(p.0[15..].iter().all(|&x| x == 0));
    }

    #[test]
    fn pixels_are_column_major_be() {
        let mut rgb = vec![0u8; 128 * 128 * 3];
        let mut put = |x: usize, y: usize, c: [u8; 3]| {
            rgb[(y * 128 + x) * 3..][..3].copy_from_slice(&c);
        };
        put(0, 0, [255, 0, 0]);
        put(1, 0, [0, 255, 0]);
        put(0, 1, [0, 0, 255]);
        put(1, 1, [255, 255, 255]);
        let r = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        };
        assert_eq!(content_rect(&rgb), r);
        assert_eq!(
            encode_pixels(&rgb, r),
            [0xF8, 0x00, 0x00, 0x1F, 0x07, 0xE0, 0xFF, 0xFF]
        );
    }

    #[test]
    fn content_rect_black_is_full() {
        assert_eq!(content_rect(&vec![0u8; 128 * 128 * 3]), full());
    }

    #[test]
    fn bad_pixel_input_does_not_panic() {
        assert!(encode_pixels(&[0; 10], full()).is_empty());
        let rgb = vec![0u8; 128 * 128 * 3];
        let out = Rect {
            left: 0,
            top: 0,
            right: 129,
            bottom: 1,
        };
        assert!(encode_pixels(&rgb, out).is_empty());
    }

    #[test]
    fn prepare_layout() {
        let h = FrameHeader {
            index: 2,
            count: 1,
            delay_ms: 7,
            rect: Rect {
                left: 3,
                top: 4,
                right: 103,
                bottom: 124,
            },
        };
        let p = prepare_packet(&h).unwrap();
        // 100 * 120 * 2 = 24000 = 0x5DC0
        assert_eq!(&p.0[..7], &[165, 2, 1, 7, 0xC0, 0x5D, 0]);
        assert_eq!(&p.0[8..18], &[3, 4, 103, 124, 0, 0, 0, 0, 0, 0]);
        assert!(p.0[18..].iter().all(|&x| x == 0));
        let sum = p.0[..8].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(sum, 0xFF);
    }

    #[test]
    fn prepare_ready_needs_echo_and_flag() {
        let mut r = [0u8; 64];
        assert!(!prepare_ready(&r));
        r[0] = 165;
        assert!(!prepare_ready(&r));
        r[1] = 1;
        assert!(prepare_ready(&r));
        r[0] = 1;
        assert!(!prepare_ready(&r));
    }

    #[test]
    fn chunks_count_and_last_len() {
        let data: Vec<u8> = (0..32768u32).map(|i| (i % 251) as u8).collect();
        let v = data_packets(&head(1, 1, full()), &data).unwrap();
        assert_eq!(v.len(), 586);
        assert_eq!(&v[0].0[..7], &[37, 1, 1, 0, 0, 0, 56]);
        assert_eq!(&v[0].0[8..], &data[..56]);
        let last = &v[585];
        assert_eq!(last.0[6], 8);
        assert_eq!(u16::from_le_bytes([last.0[4], last.0[5]]), 585);
        assert_eq!(&last.0[8..16], &data[32760..]);
        assert!(last.0[16..].iter().all(|&x| x == 0));
        for p in &v {
            let sum = p.0[..8].iter().fold(0u8, |a, &b| a.wrapping_add(b));
            assert_eq!(sum, 0xFF);
        }
    }

    #[test]
    fn rejects_out_of_range() {
        let rect = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        };
        assert_eq!(prepare_packet(&head(5, 1, rect)), Err(ScreenError::Index));
        assert_eq!(prepare_packet(&head(3, 3, rect)), Err(ScreenError::Index));
        assert!(prepare_packet(&head(193, 194, rect)).is_ok());
        assert_eq!(prepare_packet(&head(0, 0, rect)), Err(ScreenError::Count));
        assert_eq!(prepare_packet(&head(0, 195, rect)), Err(ScreenError::Count));
        let wide = Rect { right: 129, ..rect };
        assert_eq!(prepare_packet(&head(0, 1, wide)), Err(ScreenError::Rect));
        let empty = Rect { right: 0, ..rect };
        assert_eq!(prepare_packet(&head(0, 1, empty)), Err(ScreenError::Rect));
        assert_eq!(
            data_packets(&head(0, 1, rect), &[0; 7]),
            Err(ScreenError::Length)
        );
        let ok = ClockTime {
            year: 2028,
            month: 2,
            day: 29,
            hour: 23,
            minute: 59,
            second: 59,
        };
        assert!(clock_packet(&ok).is_ok());
        for t in [
            ClockTime { month: 13, ..ok },
            ClockTime { year: 2027, ..ok },
            ClockTime { year: 2019, ..ok },
            ClockTime { year: 2100, ..ok },
            ClockTime { day: 0, ..ok },
            ClockTime { hour: 24, ..ok },
            ClockTime { minute: 60, ..ok },
            ClockTime { second: 60, ..ok },
        ] {
            assert_eq!(clock_packet(&t), Err(ScreenError::Time), "{t:?}");
        }
    }
}
