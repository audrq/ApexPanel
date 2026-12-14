//! Resim ve GIF okuma. Tüm hatalar kullanıcıya Türkçe döner; boyutlar
//! çözmeden önce denetlenir, GIF kare sayısı sınırlıdır (panik yok).

use crate::design::Fit;
use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, ImageDecoder, ImageReader, RgbaImage};
use std::io::BufReader;
use std::path::Path;

/// En büyük kabul edilen dosya boyutu (bayt).
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// En büyük kabul edilen kenar (piksel).
const MAX_EDGE: u32 = 8192;
/// GIF için kenar sınırı (her kare tam tuval olarak açılır).
const MAX_GIF_EDGE: u32 = 2048;
/// GIF kare üst sınırı.
const MAX_GIF_FRAMES: usize = 194;

fn check_file(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Dosya okunamadı '{}': {e}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "Dosya çok büyük (en fazla 20 MB olabilir): '{}'",
            path.display()
        ));
    }
    Ok(())
}

fn check_dimensions(path: &Path, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!(
            "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}'",
            path.display()
        ));
    }
    if width > MAX_EDGE || height > MAX_EDGE {
        return Err(format!(
            "Resim kenarı çok büyük (en fazla 8192 piksel olabilir): '{}' ({width}x{height})",
            path.display()
        ));
    }
    Ok(())
}

/// PNG/JPEG/GIF dosyasını RGBA olarak okur.
///
/// Dosya boyutu ve kenar uzunlukları çözmeden önce denetlenir
/// (dosya ≤ 20 MB, kenar ≤ 8192).
pub fn load_image(path: &Path) -> Result<RgbaImage, String> {
    check_file(path)?;
    // Önce yalnızca başlığı okuyarak boyutları denetle.
    let (width, height) = {
        let reader = ImageReader::open(path)
            .map_err(|e| format!("Resim dosyası okunamadı '{}': {e}", path.display()))?;
        let reader = reader.with_guessed_format().map_err(|e| {
            format!(
                "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
                path.display()
            )
        })?;
        reader.into_dimensions().map_err(|e| {
            format!(
                "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
                path.display()
            )
        })?
    };
    check_dimensions(path, width, height)?;

    let reader = ImageReader::open(path)
        .map_err(|e| format!("Resim dosyası okunamadı '{}': {e}", path.display()))?;
    let reader = reader.with_guessed_format().map_err(|e| {
        format!(
            "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
            path.display()
        )
    })?;
    let img = reader.decode().map_err(|e| {
        format!(
            "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
            path.display()
        )
    })?;
    Ok(img.to_rgba8())
}

/// Gecikmeyi 1..=255 ms aralığına kırpar; 0 değeri 100 ms olur.
fn clamp_delay_ms(ms: u32) -> u8 {
    if ms == 0 {
        100
    } else {
        ms.min(255) as u8
    }
}

/// RGBA piksel dizisini 128×128 RGB arabelleğine ölçekler (siyah üzerine).
fn scale_to_screen(pixels: &[u8], src_w: u32, src_h: u32, fit: Fit) -> Vec<u8> {
    let mut out = vec![0u8; 128 * 128 * 3];
    let needed = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|n| n.checked_mul(4));
    let Some(needed) = needed else {
        return out;
    };
    if src_w == 0 || src_h == 0 || pixels.len() < needed {
        return out;
    }
    let (scale_x, scale_y) = match fit {
        Fit::Stretch => (128.0 / src_w as f64, 128.0 / src_h as f64),
        Fit::Contain => {
            let s = (128.0 / src_w as f64).min(128.0 / src_h as f64);
            (s, s)
        }
        Fit::Cover => {
            let s = (128.0 / src_w as f64).max(128.0 / src_h as f64);
            (s, s)
        }
    };
    let scaled_w = ((src_w as f64 * scale_x).round() as i64).max(1);
    let scaled_h = ((src_h as f64 * scale_y).round() as i64).max(1);
    let origin_x = (128i64 - scaled_w) / 2;
    let origin_y = (128i64 - scaled_h) / 2;
    let x0 = origin_x.max(0);
    let x1 = (origin_x + scaled_w).min(128);
    let y0 = origin_y.max(0);
    let y1 = (origin_y + scaled_h).min(128);
    for dy in y0..y1 {
        let sy = ((dy - origin_y) * src_h as i64 / scaled_h).clamp(0, src_h as i64 - 1);
        for dx in x0..x1 {
            let sx = ((dx - origin_x) * src_w as i64 / scaled_w).clamp(0, src_w as i64 - 1);
            let si = ((sy as usize * src_w as usize) + sx as usize) * 4;
            let alpha = pixels[si + 3] as u32;
            if alpha == 0 {
                continue;
            }
            let di = (((dy as usize) * 128) + dx as usize) * 3;
            for c in 0..3 {
                out[di + c] = ((pixels[si + c] as u32 * alpha) / 255) as u8;
            }
        }
    }
    out
}

/// GIF dosyasını 128×128 RGB karelerine (ve gecikmelerine) çevirir.
///
/// En fazla 194 kare kabul edilir; gecikme 1..=255 ms aralığına
/// kırpılır (0 → 100 ms).
pub fn load_gif(path: &Path, fit: Fit) -> Result<Vec<(Vec<u8>, u8)>, String> {
    check_file(path)?;
    let file = std::fs::File::open(path)
        .map_err(|e| format!("GIF dosyası okunamadı '{}': {e}", path.display()))?;
    let decoder = GifDecoder::new(BufReader::new(file)).map_err(|e| {
        format!(
            "GIF dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
            path.display()
        )
    })?;
    // Çözmeden önce mantıksal ekran boyutunu denetle.
    let (logical_w, logical_h) = decoder.dimensions();
    check_dimensions(path, logical_w, logical_h)?;
    if logical_w > MAX_GIF_EDGE || logical_h > MAX_GIF_EDGE {
        return Err(format!(
            "GIF kenarı çok büyük (en fazla 2048 piksel olabilir): '{}'",
            path.display()
        ));
    }

    let canvas_len = (logical_w as usize)
        .checked_mul(logical_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "GIF boyutları çok büyük".to_string())?;
    let mut canvas = vec![0u8; canvas_len];
    let mut frames: Vec<(Vec<u8>, u8)> = Vec::new();

    for frame in decoder.into_frames() {
        if frames.len() >= MAX_GIF_FRAMES {
            return Err(format!(
                "GIF en fazla {MAX_GIF_FRAMES} kare içerebilir: '{}'",
                path.display()
            ));
        }
        let frame = frame.map_err(|e| {
            format!(
                "GIF dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
                path.display()
            )
        })?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay_ms = clamp_delay_ms(num / den.max(1));
        let (fw, fh) = frame.buffer().dimensions();
        let left = frame.left();
        let top = frame.top();
        let buffer: &[u8] = frame.buffer().as_raw();
        let needed = (fw as usize)
            .checked_mul(fh as usize)
            .and_then(|n| n.checked_mul(4));
        let Some(needed) = needed else {
            return Err(format!(
                "GIF dosyası bozuk veya desteklenmeyen biçimde: '{}'",
                path.display()
            ));
        };
        if buffer.len() < needed {
            return Err(format!(
                "GIF dosyası bozuk veya desteklenmeyen biçimde: '{}'",
                path.display()
            ));
        }
        // `image` kareleri çoğunlukla tüm tuvale birleştirip (disposal dahil) verir: o zaman
        // olduğu gibi al. Parça kare gelirse tuvalin üzerine işle.
        let full = left == 0 && top == 0 && fw == logical_w && fh == logical_h;
        if full {
            canvas.copy_from_slice(&buffer[..needed]);
        }
        for row in 0..if full { 0 } else { fh } {
            let cy = top.saturating_add(row);
            if cy >= logical_h {
                continue;
            }
            for col in 0..fw {
                let cx = left.saturating_add(col);
                if cx >= logical_w {
                    continue;
                }
                let si = ((row as usize * fw as usize) + col as usize) * 4;
                let alpha = buffer[si + 3];
                if alpha == 0 {
                    continue;
                }
                let di = ((cy as usize * logical_w as usize) + cx as usize) * 4;
                if alpha == 255 {
                    canvas[di..di + 4].copy_from_slice(&buffer[si..si + 4]);
                } else {
                    let a = alpha as u32;
                    for c in 0..3 {
                        canvas[di + c] = ((buffer[si + c] as u32 * a
                            + canvas[di + c] as u32 * (255 - a))
                            / 255) as u8;
                    }
                    canvas[di + 3] = 255;
                }
            }
        }
        let rgb = scale_to_screen(&canvas, logical_w, logical_h, fit);
        frames.push((rgb, delay_ms));
    }
    if frames.is_empty() {
        return Err(format!("GIF içinde kare bulunamadı: '{}'", path.display()));
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TmpDir(std::path::PathBuf);
    impl TmpDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "apex-screen-test-{}-{}",
                tag,
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TmpDir(p)
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Geçerli en küçük GIF'i üretir: 1×1, verilen sayıda kare.
    /// LZW kodu: 2 bitlik en küçük kod boyutu ile [temizle, piksel 0, bitiş].
    fn make_gif(frame_count: usize, delay_cs: u16) -> Vec<u8> {
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"GIF89a");
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.push(0xF0); // genel renk tablosu var, 2 giriş
        b.push(0);
        b.push(0);
        b.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        for _ in 0..frame_count {
            // Grafik denetim uzantısı: 21 F9 04 <delay> <saydamlık> 00
            b.extend_from_slice(&[0x21, 0xF9, 4, 0]);
            b.extend_from_slice(&delay_cs.to_le_bytes());
            b.extend_from_slice(&[0, 0]);
            // Görüntü tanımlayıcı: 1×1, (0,0)
            b.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            b.push(2); // LZW en küçük kod boyutu
            b.push(2);
            b.extend_from_slice(&[0x44, 0x01]);
            b.push(0);
        }
        b.push(0x3B);
        b
    }

    #[test]
    fn gif_over_limit_is_error() {
        let t = TmpDir::new("gif-limit");
        let path = t.0.join("cok-kare.gif");
        std::fs::write(&path, make_gif(195, 10)).unwrap();
        let err = load_gif(&path, Fit::Contain).unwrap_err();
        assert!(err.contains("194"), "{err}");

        // Sınırda (194 kare) geçerli olmalı; gecikme 10cs = 100ms.
        let path = t.0.join("tam.gif");
        std::fs::write(&path, make_gif(194, 10)).unwrap();
        let frames = load_gif(&path, Fit::Contain).unwrap();
        assert_eq!(frames.len(), 194);
        assert_eq!(frames[0].0.len(), 128 * 128 * 3);
        assert_eq!(frames[0].1, 100);
    }

    #[test]
    fn broken_file_is_error() {
        let t = TmpDir::new("broken");
        let path = t.0.join("bozuk.png");
        std::fs::write(&path, b"bu bir resim degil").unwrap();
        assert!(load_image(&path).is_err());
        let gif = t.0.join("bozuk.gif");
        std::fs::write(&gif, b"bu bir gif degil").unwrap();
        assert!(load_gif(&gif, Fit::Contain).is_err());
        // Var olmayan dosya da hata (panik yok).
        assert!(load_image(&t.0.join("yok.png")).is_err());
    }
}
