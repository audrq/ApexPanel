//! Resim ve GIF okuma. Tüm hatalar kullanıcıya Türkçe döner; boyutlar
//! çözmeden önce denetlenir, GIF kare sayısı sınırlıdır (panik yok).

use crate::design::Fit;
use crate::render;
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use apex_proto::screen::{content_rect, Rect, CHUNK};
use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, ImageDecoder, ImageReader, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::BufReader;
use std::path::Path;

/// En büyük kabul edilen dosya boyutu (bayt).
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// En büyük kabul edilen kenar (piksel).
const MAX_EDGE: u32 = 8192;
/// GIF için kenar sınırı (her kare tam tuval olarak açılır).
const MAX_GIF_EDGE: u32 = 2048;
/// GIF kare üst sınırı (kaynak dosyaya uygulanır).
const MAX_GIF_FRAMES: usize = 194;
/// Cihazın kabul ettiği en büyük kare gecikmesi (ms).
const MAX_DELAY_MS: u8 = 255;

/// GIF akıcılık seçimi: tüm kareler, dengeli (2→1), hızlı (3→1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum GifQuality {
    /// Her kare kalır (birebir aynı ardışık kareler 255 ms'e kadar birleşir).
    #[default]
    Full,
    /// Ardışık 2 kareden ilki kalır.
    Balanced,
    /// Ardışık 3 kareden ilki kalır.
    Fast,
}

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

/// Piksel verisini çözmeden yalnızca başlıktan resmin boyutlarını okur ve sınırları denetler.
pub fn image_dimensions(path: &Path) -> Result<(u32, u32), String> {
    check_file(path)?;
    let reader = ImageReader::open(path)
        .map_err(|e| format!("Resim dosyası okunamadı '{}': {e}", path.display()))?;
    let reader = reader.with_guessed_format().map_err(|e| {
        format!(
            "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
            path.display()
        )
    })?;
    let (width, height) = reader.into_dimensions().map_err(|e| {
        format!(
            "Resim dosyası bozuk veya desteklenmeyen biçimde: '{}': {e}",
            path.display()
        )
    })?;
    check_dimensions(path, width, height)?;
    Ok((width, height))
}

/// PNG/JPEG/GIF dosyasını RGBA olarak okur.
///
/// Dosya boyutu ve kenar uzunlukları çözmeden önce denetlenir
/// (dosya ≤ 20 MB, kenar ≤ 8192).
pub fn load_image(path: &Path) -> Result<RgbaImage, String> {
    image_dimensions(path)?;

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
        ms.min(u32::from(MAX_DELAY_MS)) as u8
    }
}

/// RGBA piksel dizisini 128×128 RGB arabelleğine ölçekler (siyah üzerine).
/// Çizim formülü `render::draw_image` ile ortaktır.
fn scale_to_screen(
    pixels: &[u8],
    src_w: u32,
    src_h: u32,
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
) -> Vec<u8> {
    let mut out = vec![0u8; usize::from(SCREEN_WIDTH) * usize::from(SCREEN_HEIGHT) * 3];
    render::draw_image(
        &mut out,
        pixels,
        src_w,
        src_h,
        0,
        0,
        i32::from(SCREEN_WIDTH),
        i32::from(SCREEN_HEIGHT),
        fit,
        zoom,
        i32::from(offset_x),
        i32::from(offset_y),
    );
    out
}

/// Her GIF karesini tuvale birleştirip `handle`e verir. `limit`: yalnız ilk N kare
/// (önizleme için); `None`: tüm kareler (194 sınırı kaynağa uygulanır). `cancelled`
/// doğru döndüğünde çözümleme kareler arasında erken bitirilir.
fn each_gif_frame(
    path: &Path,
    limit: Option<usize>,
    cancelled: impl Fn() -> bool,
    mut handle: impl FnMut(&[u8], u32, u32, u8) -> Result<(), String>,
) -> Result<(), String> {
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
    let mut count = 0usize;
    let mut frames = decoder.into_frames();
    loop {
        if cancelled() {
            return Err("GIF çözümü iptal edildi".into());
        }
        if limit.is_some_and(|lim| count >= lim) {
            break;
        }
        let Some(next) = frames.next() else {
            break;
        };
        if cancelled() {
            return Err("GIF çözümü iptal edildi".into());
        }
        if count >= MAX_GIF_FRAMES {
            return Err(format!(
                "GIF en fazla {MAX_GIF_FRAMES} kare içerebilir: '{}'",
                path.display()
            ));
        }
        let frame = next.map_err(|e| {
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
        if cancelled() {
            return Err("GIF çözümü iptal edildi".into());
        }
        handle(&canvas, logical_w, logical_h, delay_ms)?;
        count += 1;
    }
    if count == 0 {
        return Err(format!("GIF içinde kare bulunamadı: '{}'", path.display()));
    }
    Ok(())
}

/// Bir kareyi önbellek boyutuna (≤1024) küçültüp 128×128 RGB'ye ölçekler.
/// Tasarım arka planı da büyük resimleri aynı `shrink` ile küçülttüğünden ikisi
/// aynı zoom/kaydırmada aynı pikseli verir.
fn scaled_frame(
    canvas: &[u8],
    w: u32,
    h: u32,
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
) -> Result<Vec<u8>, String> {
    if w.max(h) <= render::CACHE_EDGE {
        return Ok(scale_to_screen(canvas, w, h, fit, zoom, offset_x, offset_y));
    }
    let img = RgbaImage::from_raw(w, h, canvas.to_vec())
        .ok_or_else(|| "GIF karesi okunamadı".to_string())?;
    let img = render::shrink(img);
    Ok(scale_to_screen(
        img.as_raw(),
        img.width(),
        img.height(),
        fit,
        zoom,
        offset_x,
        offset_y,
    ))
}

/// GIF dosyasını 128×128 RGB karelerine (ve gecikmelerine) çevirir; fit/zoom/kaydırma
/// `render::draw_image` formülüyle uygulanır. Kaynak en fazla 194 kare olabilir.
pub fn load_gif(
    path: &Path,
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
) -> Result<Vec<(Vec<u8>, u8)>, String> {
    let mut frames = Vec::new();
    each_gif_frame(path, None, || false, |canvas, w, h, delay_ms| {
        let rgb = scaled_frame(canvas, w, h, fit, zoom, offset_x, offset_y)?;
        frames.push((rgb, delay_ms));
        Ok(())
    })?;
    Ok(frames)
}

/// GIF'in ilk karesini (tuvale birleştirilmiş, önbellek kenarına küçültülmüş RGBA)
/// okur; yalnız ilk kare çözülür. Önizleme, gönderilecek ilk kareyle aynı kaynaktan çizilir.
pub fn load_gif_first(path: &Path) -> Result<RgbaImage, String> {
    let mut first = None;
    each_gif_frame(path, Some(1), || false, |canvas, w, h, _| {
        let img = RgbaImage::from_raw(w, h, canvas.to_vec())
            .ok_or_else(|| "GIF karesi okunamadı".to_string())?;
        first = Some(render::shrink(img));
        Ok(())
    })?;
    first.ok_or_else(|| format!("GIF içinde kare bulunamadı: '{}'", path.display()))
}

/// GIF'in tek çözümle elde edilen özeti: ilk kare (önbellek boyutuna küçültülmüş),
/// tüm karelerin kaynak içerik dikdörtgeni (None = tam ekran) ve ekrandaki sıra için
/// kare sayıları `[Hızlı, Dengeli, Tüm kareler]`.
pub struct GifAnalysis {
    pub first: RgbaImage,
    pub source_rect: Option<Rect>,
    pub counts: [usize; 3],
    pub source_frames: usize,
}

fn source_bounds(raw: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let wu = w as usize;
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0u32, 0u32);
    for (i, px) in raw.as_chunks::<4>().0.iter().enumerate() {
        if px[3] != 0 && (px[0] | px[1] | px[2]) != 0 {
            let x = (i % wu) as u32;
            let y = (i / wu) as u32;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    (right > 0).then_some((left, top, right, bottom))
}

/// GIF dosyasını bir kez çözer: ilk kare hazır olunca `on_first` çağrılır, ardından
/// tüm karelerin kaynak dikdörtgeni ve üç akıcılık seçeneğinin kare sayıları hesaplanır.
/// Kareler ölçeklenmiş halde bellekte tutulmaz; 194 kaynak kare sınırı geçerlidir.
/// `cancelled` doğru döndüğünde çözümleme kareler arasında iptal edilir.
pub fn analyze_gif(
    path: &Path,
    on_first: impl FnOnce(&RgbaImage),
    cancelled: impl Fn() -> bool,
) -> Result<GifAnalysis, String> {
    let mut frames: Vec<(Vec<u8>, u8)> = Vec::new();
    let mut first: Option<RgbaImage> = None;
    let mut on_first = Some(on_first);
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    let mut blank = false;
    each_gif_frame(path, None, cancelled, |canvas, w, h, delay_ms| {
        let (sw, sh) = render::cached_dimensions(w, h);
        let prepared = if (sw, sh) == (w, h) {
            None
        } else {
            let img = RgbaImage::from_raw(w, h, canvas.to_vec())
                .ok_or_else(|| "GIF karesi okunamadı".to_string())?;
            Some(render::shrink(img))
        };
        {
            let raw = prepared.as_ref().map_or(canvas, |img| img.as_raw());
            match source_bounds(raw, sw, sh) {
                Some((l, t, r, b)) => {
                    bounds = Some(match bounds {
                        Some((ol, ot, or, ob)) => (ol.min(l), ot.min(t), or.max(r), ob.max(b)),
                        None => (l, t, r, b),
                    });
                }
                None => blank = true,
            }
        }
        let rgb = {
            let raw = prepared.as_ref().map_or(canvas, |img| img.as_raw());
            scale_to_screen(raw, sw, sh, Fit::Contain, 100, 0, 0)
        };
        frames.push((rgb, delay_ms));
        if first.is_none() {
            let img = match prepared {
                Some(img) => img,
                None => RgbaImage::from_raw(sw, sh, canvas.to_vec())
                    .ok_or_else(|| "GIF karesi okunamadı".to_string())?,
            };
            if let Some(cb) = on_first.take() {
                cb(&img);
            }
            first = Some(img);
        }
        Ok(())
    })?;
    let first =
        first.ok_or_else(|| format!("GIF içinde kare bulunamadı: '{}'", path.display()))?;
    let source_frames = frames.len();
    let counts = [
        decimation_plan(&frames, GifQuality::Fast).len(),
        decimation_plan(&frames, GifQuality::Balanced).len(),
        decimation_plan(&frames, GifQuality::Full).len(),
    ];
    let source_rect = if blank {
        None
    } else {
        bounds.map(|(l, t, r, b)| Rect {
            left: l.min(u32::from(u16::MAX)) as u16,
            top: t.min(u32::from(u16::MAX)) as u16,
            right: r.min(u32::from(u16::MAX)) as u16,
            bottom: b.min(u32::from(u16::MAX)) as u16,
        })
    };
    Ok(GifAnalysis {
        first,
        source_rect,
        counts,
        source_frames,
    })
}

fn skip_gif_sub_blocks(data: &[u8], mut p: usize) -> Result<usize, String> {
    loop {
        let len = *data
            .get(p)
            .ok_or_else(|| "GIF dosyası eksik".to_string())? as usize;
        p += 1;
        if len == 0 {
            return Ok(p);
        }
        p = p
            .checked_add(len)
            .filter(|&end| end <= data.len())
            .ok_or_else(|| "GIF dosyası eksik".to_string())?;
    }
}

/// GIF verisindeki kare (görüntü tanımlayıcı) sayısını çözmeden sayar.
pub fn count_gif_frames(data: &[u8]) -> Result<usize, String> {
    if data.len() < 6 || (&data[..6] != b"GIF87a" && &data[..6] != b"GIF89a") {
        return Err("GIF başlığı yok".into());
    }
    if data.len() < 13 {
        return Err("GIF dosyası eksik".into());
    }
    let logical_w = u16::from_le_bytes([data[6], data[7]]);
    let logical_h = u16::from_le_bytes([data[8], data[9]]);
    if logical_w == 0 || logical_h == 0 {
        return Err(format!("GIF boyutu geçersiz: {logical_w}x{logical_h}"));
    }
    if u32::from(logical_w) > MAX_GIF_EDGE || u32::from(logical_h) > MAX_GIF_EDGE {
        return Err(format!(
            "GIF kenarı çok büyük (en fazla {MAX_GIF_EDGE} piksel olabilir): {logical_w}x{logical_h}"
        ));
    }
    let packed = data[10];
    let mut p = 13usize;
    if packed & 0x80 != 0 {
        let table = 3usize
            .checked_mul(1usize << ((packed & 7) + 1))
            .ok_or_else(|| "GIF dosyası bozuk".to_string())?;
        p = p
            .checked_add(table)
            .filter(|&end| end <= data.len())
            .ok_or_else(|| "GIF dosyası eksik".to_string())?;
    }
    let mut count = 0usize;
    loop {
        let block = *data
            .get(p)
            .ok_or_else(|| "GIF dosyası eksik".to_string())?;
        match block {
            0x3B => break,
            0x21 => {
                p = p
                    .checked_add(2)
                    .filter(|&v| v <= data.len())
                    .ok_or_else(|| "GIF dosyası eksik".to_string())?;
                p = skip_gif_sub_blocks(data, p)?;
            }
            0x2C => {
                count += 1;
                let packed = *data
                    .get(p + 9)
                    .ok_or_else(|| "GIF dosyası eksik".to_string())?;
                p += 10;
                if packed & 0x80 != 0 {
                    let table = 3usize
                        .checked_mul(1usize << ((packed & 7) + 1))
                        .ok_or_else(|| "GIF dosyası bozuk".to_string())?;
                    p = p
                        .checked_add(table)
                        .filter(|&end| end <= data.len())
                        .ok_or_else(|| "GIF dosyası eksik".to_string())?;
                }
                p = p
                    .checked_add(1)
                    .filter(|&v| v <= data.len())
                    .ok_or_else(|| "GIF dosyası eksik".to_string())?;
                p = skip_gif_sub_blocks(data, p)?;
            }
            _ => return Err("GIF bloğu tanınmadı".into()),
        }
    }
    if count == 0 {
        return Err("GIF içinde kare bulunamadı".into());
    }
    Ok(count)
}

fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn frames_rect<'a>(frames: impl Iterator<Item = &'a (Vec<u8>, u8)>) -> Rect {
    frames
        .map(|(rgb, _)| content_rect(rgb))
        .reduce(union)
        .unwrap_or(Rect::FULL)
}

/// Kare sayısı ve içerik dikdörtgeninden süre tahmini: `upload`daki gibi tek birleşik
/// dikdörtgen, 56 baytlık paketler ve ölçülen ~3,48 ms/paket (2026-12-21).
pub fn duration_ms_for(frame_count: usize, rect: Rect) -> u64 {
    let w = u64::from(rect.right.saturating_sub(rect.left));
    let h = u64::from(rect.bottom.saturating_sub(rect.top));
    let packets = (w * h * 2).div_ceil(CHUNK as u64);
    let total = frame_count as u64 * packets;
    (total * 348) / 100
}

/// Bir RGB karesinin içerik dikdörtgeninden süre tahmini (ms); ilk kare yaklaşımı için.
pub fn duration_ms_for_rgb(frame_count: usize, rgb: &[u8]) -> u64 {
    duration_ms_for(frame_count, content_rect(rgb))
}

/// Kaynak içerik dikdörtgenini verilen yerleştirmeyle 128×128'e yansıtıp süre tahmini (ms).
#[allow(clippy::too_many_arguments)]
pub fn duration_ms_from_source(
    source_rect: Option<Rect>,
    src_w: u32,
    src_h: u32,
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
    frame_count: usize,
) -> u64 {
    let rect = match source_rect {
        Some(rect) => crate::place::project_source_rect(
            rect, src_w, src_h, fit, zoom, offset_x, offset_y,
        )
        .unwrap_or(Rect::FULL),
        None => Rect::FULL,
    };
    duration_ms_for(frame_count, rect)
}

/// Karelerin `content_rect` birleşiminden gönderim süresi tahmini (ms).
pub fn estimate_duration_ms(frames: &[(Vec<u8>, u8)]) -> u64 {
    duration_ms_for(frames.len(), frames_rect(frames.iter()))
}

fn sum_delay(frames: &[(Vec<u8>, u8)], start: usize, end: usize) -> u8 {
    let sum: u32 = frames[start..end]
        .iter()
        .map(|(_, delay)| u32::from(*delay))
        .sum();
    sum.min(u32::from(MAX_DELAY_MS)) as u8
}

fn group_plan(frames: &[(Vec<u8>, u8)], group: usize) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < frames.len() {
        let end = (start + group).min(frames.len());
        out.push((start, sum_delay(frames, start, end)));
        start = end;
    }
    out
}

/// Birebir aynı ardışık kareleri toplam süreleri 255 ms'i aşmadıkça birleştirir;
/// kaynak en az 2 kareyse sonuç en az 2 kare kalır.
fn merge_identical(frames: &[(Vec<u8>, u8)], plan: Vec<(usize, u8)>) -> Vec<(usize, u8)> {
    let mut out: Vec<(usize, u8)> = Vec::with_capacity(plan.len());
    for (pos, (idx, delay)) in plan.iter().copied().enumerate() {
        let out_len = out.len();
        if let Some((last_idx, last_delay)) = out.last_mut() {
            let sum = u16::from(*last_delay) + u16::from(delay);
            let last_pos = pos + 1 == plan.len();
            if frames[*last_idx].0 == frames[idx].0
                && sum <= u16::from(MAX_DELAY_MS)
                && !(out_len == 1 && last_pos)
            {
                *last_delay = sum as u8;
                continue;
            }
        }
        out.push((idx, delay));
    }
    out
}

/// Seyreltme planı: (kaynak dizini, yeni gecikme). Grupların ilki kalır, süreler
/// toplanıp 255'e kırpılır; kaynak ≥2 kareyse sonuç ≥2 kare (tek kare sabit resim sayılır).
fn decimation_plan(frames: &[(Vec<u8>, u8)], quality: GifQuality) -> Vec<(usize, u8)> {
    if frames.is_empty() {
        return Vec::new();
    }
    let group = match quality {
        GifQuality::Full => 1,
        GifQuality::Balanced => 2,
        GifQuality::Fast => 3,
    };
    let mut g = group;
    let mut plan = group_plan(frames, g);
    while plan.len() < 2 && frames.len() >= 2 && g > 1 {
        g -= 1;
        plan = group_plan(frames, g);
    }
    merge_identical(frames, plan)
}

/// Kareleri seçeneğe göre seyrekleştirir (grubun ilk karesi kalır, süreler toplanır).
pub fn decimate_frames(
    frames: Vec<(Vec<u8>, u8)>,
    quality: GifQuality,
) -> Vec<(Vec<u8>, u8)> {
    let plan = decimation_plan(&frames, quality);
    let mut slots: Vec<Option<Vec<u8>>> = frames.into_iter().map(|(rgb, _)| Some(rgb)).collect();
    plan.into_iter()
        .map(|(i, delay)| {
            let rgb = slots
                .get_mut(i)
                .and_then(Option::take)
                .unwrap_or_default();
            (rgb, delay)
        })
        .collect()
}

/// Seyreltilmiş kare sayısı ve gönderim süresi tahmini (ms); `upload`daki birleşik
/// `content_rect` hesabı korunan kareler üzerinden yapılır.
pub fn decimated_stats(frames: &[(Vec<u8>, u8)], quality: GifQuality) -> (usize, u64) {
    let plan = decimation_plan(frames, quality);
    let rect = frames_rect(plan.iter().map(|&(i, _)| &frames[i]));
    (plan.len(), duration_ms_for(plan.len(), rect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Background, Design};
    use crate::{Renderer, Values};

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
            // [temizle=4, piksel=1 (beyaz), bitiş=5]
            b.extend_from_slice(&[0x4C, 0x01]);
            b.push(0);
        }
        b.push(0x3B);
        b
    }

    fn frame(color: u8, delay: u8) -> (Vec<u8>, u8) {
        (vec![color; 128 * 128 * 3], delay)
    }

    #[test]
    fn gif_over_limit_is_error() {
        let t = TmpDir::new("gif-limit");
        let path = t.0.join("cok-kare.gif");
        std::fs::write(&path, make_gif(195, 10)).unwrap();
        let err = load_gif(&path, Fit::Contain, 100, 0, 0).unwrap_err();
        assert!(err.contains("194"), "{err}");

        // Sınırda (194 kare) geçerli olmalı; gecikme 10cs = 100ms.
        let path = t.0.join("tam.gif");
        std::fs::write(&path, make_gif(194, 10)).unwrap();
        let frames = load_gif(&path, Fit::Contain, 100, 0, 0).unwrap();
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
        assert!(load_gif(&gif, Fit::Contain, 100, 0, 0).is_err());
        assert!(load_gif_first(&gif).is_err());
        // Var olmayan dosya da hata (panik yok).
        assert!(load_image(&t.0.join("yok.png")).is_err());
    }

    #[test]
    fn decimate_groups_sums_delays_and_clamps() {
        let frames = vec![
            frame(1, 100),
            frame(2, 100),
            frame(3, 100),
            frame(4, 100),
        ];
        let full = decimate_frames(frames.clone(), GifQuality::Full);
        assert_eq!(full, frames);
        let balanced = decimate_frames(frames.clone(), GifQuality::Balanced);
        assert_eq!(balanced.len(), 2);
        assert_eq!(balanced[0].0, frames[0].0);
        assert_eq!(balanced[1].0, frames[2].0);
        assert_eq!((balanced[0].1, balanced[1].1), (200, 200));
        let fast = decimate_frames(frames, GifQuality::Fast);
        assert_eq!(fast.len(), 2);
        assert_eq!(fast[0].0, vec![1; 128 * 128 * 3]);
        assert_eq!(fast[0].1, 255);
        assert_eq!(fast[1].0, vec![4; 128 * 128 * 3]);
        assert_eq!(fast[1].1, 100);

        // Toplam 255'i aşan grup bölünmez, 255'e kırpılır.
        let heavy = vec![frame(1, 200), frame(2, 200), frame(3, 100), frame(4, 100)];
        let balanced = decimate_frames(heavy, GifQuality::Balanced);
        assert_eq!(balanced.len(), 2);
        assert_eq!((balanced[0].1, balanced[1].1), (255, 200));
    }

    #[test]
    fn identical_frames_merge_in_full_and_min_two_kept() {
        // Tam seçeneğinde de aynı ardışık kareler toplam ≤255 ise birleşir.
        let frames = vec![frame(1, 50), frame(1, 60), frame(2, 70)];
        let out = decimate_frames(frames, GifQuality::Full);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].1, 110);
        assert_eq!(out[1].0, vec![2; 128 * 128 * 3]);
        assert_eq!(out[1].1, 70);

        // Toplam 255'i aşarsa birleşmez.
        let over = vec![frame(1, 200), frame(1, 100)];
        let out = decimate_frames(over, GifQuality::Full);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].1, out[1].1), (200, 100));

        // Kaynak ≥2 kareyse sonuç tek kareye düşmez.
        let out = decimate_frames(vec![frame(1, 50), frame(1, 50)], GifQuality::Full);
        assert_eq!(out.len(), 2);
        let two = vec![frame(1, 40), frame(2, 50)];
        for quality in [GifQuality::Fast, GifQuality::Balanced] {
            let out = decimate_frames(two.clone(), quality);
            assert_eq!(out.len(), 2, "{quality:?}");
        }
        let three = vec![frame(1, 10), frame(2, 20), frame(3, 30)];
        let fast = decimate_frames(three, GifQuality::Fast);
        assert_eq!(fast.len(), 2);
        assert_eq!((fast[0].1, fast[1].1), (30, 30));

        // Kaynak tek kareyse tek kare kalır (bugünkü davranış).
        let out = decimate_frames(vec![frame(1, 40)], GifQuality::Balanced);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn duration_estimate_matches_measured_rate_and_union_rect() {
        let frames190: Vec<_> = (1..=190u16)
            .map(|i| (vec![(i % 250) as u8 + 1; 128 * 128 * 3], 20u8))
            .collect();
        assert_eq!(estimate_duration_ms(&frames190), 387_463);
        let frames95: Vec<_> = (1..=95u16)
            .map(|i| (vec![(i % 250) as u8 + 1; 128 * 128 * 3], 20u8))
            .collect();
        assert_eq!(estimate_duration_ms(&frames95), 193_731);

        // Dengeli 190 → 95 kare; süre tahmini 95 tam ekran kareyle aynı.
        assert_eq!(
            decimated_stats(&frames190, GifQuality::Balanced),
            (95, 193_731)
        );

        // Dikdörtgen karelerin content_rect birleşimidir.
        let mut a = vec![0u8; 128 * 128 * 3];
        a[..3].copy_from_slice(&[255, 0, 0]);
        assert_eq!(estimate_duration_ms(&[(a.clone(), 10)]), 3);
        let mut b = vec![0u8; 128 * 128 * 3];
        b[(10 * 128 + 10) * 3..][..3].copy_from_slice(&[255, 0, 0]);
        let frames = vec![(a, 10u8), (b, 10u8)];
        let packets = (11u64 * 11 * 2).div_ceil(56);
        assert_eq!(estimate_duration_ms(&frames), 2 * packets * 348 / 100);
    }

    #[test]
    fn first_frame_rect_estimate_changes_with_contain_zoom() {
        let r = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        };
        let small = duration_ms_from_source(Some(r), 2, 1, Fit::Contain, 100, 0, 0, 95);
        let large = duration_ms_from_source(Some(r), 2, 1, Fit::Contain, 200, 0, 0, 95);
        // 2×1 görsel Contain %100'de ekranın yarısı, %200'de ekranı doldurur.
        assert!(large > small, "{small} → {large}");
        assert_eq!(duration_ms_from_source(None, 2, 1, Fit::Contain, 100, 0, 0, 95), 193_731);
    }

    #[test]
    fn analyze_and_count_gif_frames() {
        let t = TmpDir::new("analyze");
        let path = t.0.join("iki.gif");
        std::fs::write(&path, make_gif(2, 10)).unwrap();
        assert_eq!(count_gif_frames(&std::fs::read(&path).unwrap()), Ok(2));
        assert_eq!(count_gif_frames(b"GIF89a"), Err("GIF dosyası eksik".into()));
        let mut first_seen = 0;
        let analysis = analyze_gif(
            &path,
            |first| {
                first_seen += 1;
                assert_eq!(first.dimensions(), (1, 1));
            },
            || false,
        )
        .unwrap();
        assert_eq!(first_seen, 1);
        assert_eq!(analysis.source_frames, 2);
        assert_eq!(analysis.counts, [2, 2, 2]);
        assert_eq!(analysis.first.dimensions(), (1, 1));
        assert_eq!(
            analysis.source_rect,
            Some(Rect {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1
            })
        );
    }

    #[test]
    fn count_gif_frames_checks_dimensions_and_rejects_missing_trailer() {
        let mut gif = make_gif(2, 10);
        assert_eq!(gif.pop(), Some(0x3B));
        assert!(count_gif_frames(&gif).is_err(), "sonlandırıcısız GIF reddedilmeli");
        let t = TmpDir::new("no-trailer");
        let path = t.0.join("sonlandiricisiz.gif");
        std::fs::write(&path, &gif).unwrap();
        assert!(
            load_gif(&path, Fit::Contain, 100, 0, 0).is_err(),
            "asıl çözücü de sonlandırıcısız GIF'i reddeder"
        );

        let mut wide = make_gif(2, 10);
        wide[6..8].copy_from_slice(&2049u16.to_le_bytes());
        assert!(count_gif_frames(&wide).unwrap_err().contains("2048"));
        let mut tall = make_gif(2, 10);
        tall[8..10].copy_from_slice(&2049u16.to_le_bytes());
        assert!(count_gif_frames(&tall).unwrap_err().contains("2048"));
        let mut zero = make_gif(2, 10);
        zero[6..8].copy_from_slice(&0u16.to_le_bytes());
        assert!(count_gif_frames(&zero).unwrap_err().contains("boyutu"));
    }

    #[test]
    fn analyze_gif_stops_early_when_cancelled() {
        let t = TmpDir::new("gif-cancel");
        let path = t.0.join("uzun.gif");
        std::fs::write(&path, make_gif(194, 10)).unwrap();
        let cancel = std::cell::Cell::new(false);
        let checked = std::cell::Cell::new(0u32);
        let first_seen = std::cell::Cell::new(false);
        let err = match analyze_gif(
            &path,
            |_| {
                first_seen.set(true);
                cancel.set(true);
            },
            || {
                checked.set(checked.get() + 1);
                cancel.get()
            },
        ) {
            Err(e) => e,
            Ok(_) => panic!("iptal edilen çözümleme başarılı dönmemeli"),
        };
        assert!(err.contains("iptal"), "{err}");
        assert!(first_seen.get(), "ilk kareden sonra iptal edilmeli");
        assert!(checked.get() <= 4, "çok fazla iptal denetimi: {}", checked.get());
    }

    #[test]
    fn gif_frame_matches_static_image_pixelwise() {
        let t = TmpDir::new("gif-static");
        let gif = t.0.join("kare.gif");
        std::fs::write(&gif, make_gif(2, 10)).unwrap();
        let first = load_gif_first(&gif).unwrap();
        let png = t.0.join("kare.png");
        first.save(&png).unwrap();
        let mut renderer = Renderer::new().unwrap();
        for (fit, zoom, ox, oy) in [
            (Fit::Cover, 150, -17, 9),
            (Fit::Contain, 175, 21, -13),
            (Fit::Contain, 100, 5, 0),
        ] {
            let frames = load_gif(&gif, fit, zoom, ox, oy).unwrap();
            let design = Design {
                background: Background {
                    color: [0, 0, 0],
                    image: Some(png.to_string_lossy().into_owned()),
                    fit,
                    zoom,
                    offset_x: ox,
                    offset_y: oy,
                },
                ..Design::default()
            };
            let out = renderer.render(&design, &Values::default());
            assert!(out.warnings.is_empty(), "{:?}", out.warnings);
            assert_eq!(frames[0].0, out.rgb, "{fit:?} zoom={zoom} offset=({ox},{oy})");
            // Önizleme (ilk kare) da cihaza gidecek kareyle aynı.
            let preview = crate::render_placed(&first, [0, 0, 0], fit, zoom, ox, oy);
            assert_eq!(preview, frames[0].0);
        }
    }
}
