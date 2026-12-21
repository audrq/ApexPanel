//! Tasarımı 128×128 RGB arabelleğine çizer.
//!
//! Yazı tipi çalışma anında `C:\Windows\Fonts\segoeui.ttf`
//! (yoksa `arial.ttf`) dosyasından yüklenir. Tüm çizimler ekran
//! sınırlarına kırpılır; kötü girdilerde panik olmaz.

use crate::design::{Design, Fit, Values, Widget, WidgetKind};
use crate::load::load_image;
use crate::place;
use fontdue::{Font, FontSettings};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::Path;

const SCREEN_W: i32 = 128;
const SCREEN_H: i32 = 128;

/// Çizim sonucu: 128×128×3 RGB arabelleği ve uyarılar (Türkçe).
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub rgb: Vec<u8>,
    pub warnings: Vec<String>,
}

/// Yazı tipli ve resim önbellekli çizici.
pub struct Renderer {
    font: Font,
    cache: HashMap<String, Result<RgbaImage, String>>,
}

fn clamped_size(size: u8) -> u16 {
    size.clamp(8, 96) as u16
}

fn blend_pixel(rgb: &mut [u8], x: i32, y: i32, fg: [u8; 4]) {
    if fg[3] == 0 || !(0..SCREEN_W).contains(&x) || !(0..SCREEN_H).contains(&y) {
        return;
    }
    let idx = ((y * SCREEN_W + x) * 3) as usize;
    let Some(dst) = rgb.get_mut(idx..idx + 3) else {
        return;
    };
    if fg[3] == 255 {
        dst[0] = fg[0];
        dst[1] = fg[1];
        dst[2] = fg[2];
    } else {
        let a = fg[3] as u32;
        for i in 0..3 {
            dst[i] = ((fg[i] as u32 * a + dst[i] as u32 * (255 - a)) / 255) as u8;
        }
    }
}

fn blend_coverage(rgb: &mut [u8], x: i32, y: i32, color: [u8; 3], cov: u8) {
    if cov == 0 {
        return;
    }
    blend_pixel(rgb, x, y, [color[0], color[1], color[2], cov]);
}

fn fill_rect(rgb: &mut [u8], x: i32, y: i32, w: i32, h: i32, color: [u8; 3]) {
    if w <= 0 || h <= 0 {
        return;
    }
    let x0 = x.max(0);
    let x1 = x.saturating_add(w).min(SCREEN_W);
    let y0 = y.max(0);
    let y1 = y.saturating_add(h).min(SCREEN_H);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for dy in y0..y1 {
        for dx in x0..x1 {
            let idx = ((dy * SCREEN_W + dx) * 3) as usize;
            if let Some(p) = rgb.get_mut(idx..idx + 3) {
                p.copy_from_slice(&color);
            }
        }
    }
}

/// Kaynak RGBA'yı hedef RGB arabelleğine, verilen alana fit/zoom/offset ile çizer;
/// ekran dışında kalan kısım kırpılır. Tasarım arka planı, parçacık resimleri ve GIF
/// kareleri aynı formülü kullanır.
#[allow(clippy::too_many_arguments)]
pub fn draw_image(
    rgb: &mut [u8],
    pixels: &[u8],
    src_w: u32,
    src_h: u32,
    area_x: i32,
    area_y: i32,
    area_w: i32,
    area_h: i32,
    fit: Fit,
    zoom_percent: u16,
    offset_x: i32,
    offset_y: i32,
) {
    if src_w == 0 || src_h == 0 || area_w <= 0 || area_h <= 0 {
        return;
    }
    let needed = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|n| n.checked_mul(4));
    let Some(needed) = needed else {
        return;
    };
    if pixels.len() < needed {
        return;
    }
    let src_w = i64::from(src_w);
    let src_h = i64::from(src_h);
    let (scaled_w, scaled_h) =
        place::scaled_size_in(area_w, area_h, src_w, src_h, fit, zoom_percent);
    let origin_x = i64::from(area_x) + (i64::from(area_w) - scaled_w) / 2 + i64::from(offset_x);
    let origin_y = i64::from(area_y) + (i64::from(area_h) - scaled_h) / 2 + i64::from(offset_y);

    let x0 = origin_x.max(0);
    let x1 = (origin_x + scaled_w).min(i64::from(SCREEN_W));
    let y0 = origin_y.max(0);
    let y1 = (origin_y + scaled_h).min(i64::from(SCREEN_H));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for dy in y0..y1 {
        let sy = (dy - origin_y) * src_h / scaled_h;
        if !(0..src_h).contains(&sy) {
            continue;
        }
        for dx in x0..x1 {
            let sx = (dx - origin_x) * src_w / scaled_w;
            if !(0..src_w).contains(&sx) {
                continue;
            }
            let si = ((sy as usize) * (src_w as usize) + sx as usize) * 4;
            blend_pixel(
                rgb,
                dx as i32,
                dy as i32,
                [pixels[si], pixels[si + 1], pixels[si + 2], pixels[si + 3]],
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_scaled_image(
    rgb: &mut [u8],
    img: &RgbaImage,
    area_x: i32,
    area_y: i32,
    area_w: i32,
    area_h: i32,
    fit: Fit,
    zoom_percent: u16,
    offset_x: i32,
    offset_y: i32,
) {
    draw_image(
        rgb,
        img.as_raw(),
        img.width(),
        img.height(),
        area_x,
        area_y,
        area_w,
        area_h,
        fit,
        zoom_percent,
        offset_x,
        offset_y,
    );
}

/// Kaynak resmi 128×128 ekrana (verilen arka plan rengi üzerine) fit/zoom/offset ile çizer.
pub fn render_placed(
    img: &RgbaImage,
    background: [u8; 3],
    fit: Fit,
    zoom_percent: u16,
    offset_x: i16,
    offset_y: i16,
) -> Vec<u8> {
    let mut rgb = vec![0u8; (SCREEN_W * SCREEN_H * 3) as usize];
    fill_rect(&mut rgb, 0, 0, SCREEN_W, SCREEN_H, background);
    draw_scaled_image(
        &mut rgb,
        img,
        0,
        0,
        SCREEN_W,
        SCREEN_H,
        fit,
        zoom_percent,
        i32::from(offset_x),
        i32::from(offset_y),
    );
    rgb
}

/// Önbellekte tutulan resim en fazla bu kenar uzunluğundadır (128 piksel × en yüksek
/// yakınlaştırma 800%); büyük fotoğraflar belleği şişirmesin.
pub const CACHE_EDGE: u32 = 1024;

/// `shrink` ile elde edilecek küçültülmüş boyutlar (aynı oran, en uzun kenar ≤ 1024).
pub fn cached_dimensions(w: u32, h: u32) -> (u32, u32) {
    let edge = w.max(h);
    if edge <= CACHE_EDGE {
        return (w, h);
    }
    let nw = (w as u64 * CACHE_EDGE as u64 / edge as u64).max(1) as u32;
    let nh = (h as u64 * CACHE_EDGE as u64 / edge as u64).max(1) as u32;
    (nw, nh)
}

pub(crate) fn shrink(img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (nw, nh) = cached_dimensions(w, h);
    if (nw, nh) == (w, h) {
        return img;
    }
    image::imageops::thumbnail(&img, nw, nh)
}

/// Parçacığın metin karşılığı (pil/DPI yoksa `--`).
fn widget_text(w: &Widget, v: &Values) -> String {
    match w.kind {
        WidgetKind::BatteryPercent => match v.battery {
            Some(b) => format!("{}%", b.min(100)),
            None => "--".into(),
        },
        WidgetKind::Dpi => match v.dpi {
            Some(d) => d.to_string(),
            None => "--".into(),
        },
        WidgetKind::Profile => v.profile.clone(),
        WidgetKind::Date => format!("{:02}.{:02}.{:04}", v.date.2, v.date.1, v.date.0),
        WidgetKind::Text => w.text.clone(),
        WidgetKind::BatteryBar | WidgetKind::Image => String::new(),
    }
}

impl Renderer {
    /// Yazı tipini yükleyerek yeni çizici oluşturur.
    pub fn new() -> Result<Renderer, String> {
        let paths = [
            Path::new(r"C:\Windows\Fonts\segoeui.ttf"),
            Path::new(r"C:\Windows\Fonts\arial.ttf"),
        ];
        let mut last_err = String::new();
        for path in paths {
            match std::fs::read(path) {
                Ok(bytes) => match Font::from_bytes(bytes.as_slice(), FontSettings::default()) {
                    Ok(font) => {
                        return Ok(Self {
                            font,
                            cache: HashMap::new(),
                        })
                    }
                    Err(e) => last_err = format!("{}: {e:?}", path.display()),
                },
                Err(e) => last_err = format!("{}: {e}", path.display()),
            }
        }
        Err(format!(
            "Yazı tipi yüklenemedi (segoeui.ttf / arial.ttf): {last_err}"
        ))
    }

    fn cached_image(&mut self, path: &str) -> &Result<RgbaImage, String> {
        self.cache
            .entry(path.to_string())
            .or_insert_with(|| load_image(Path::new(path)).map(shrink))
    }

    /// Resim önbelleğini boşaltır (dosya değişmiş olabilir ya da bellek geri verilecek).
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    fn text_width(&self, text: &str, px: u16) -> u16 {
        let mut width: f32 = 0.0;
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let (metrics, _) = self.font.rasterize(ch, px as f32);
            width += metrics.advance_width;
        }
        if !width.is_finite() || width <= 0.0 {
            0
        } else {
            width.ceil().min(u16::MAX as f32) as u16
        }
    }

    fn draw_text(&self, rgb: &mut [u8], text: &str, x: i16, y: i16, px: u16, color: [u8; 3]) {
        let size = px as f32;
        let mut pen_x = x as f32;
        let baseline = y as i32 + px as i32;
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let (metrics, bitmap) = self.font.rasterize(ch, size);
            if metrics.width > 0 && metrics.height > 0 {
                let glyph_x = pen_x.round() as i32 + metrics.xmin;
                let glyph_top = baseline - metrics.ymin - metrics.height as i32;
                for row in 0..metrics.height {
                    let gy = glyph_top + row as i32;
                    if !(0..SCREEN_H).contains(&gy) {
                        continue;
                    }
                    for col in 0..metrics.width {
                        let cov = bitmap.get(row * metrics.width + col).copied().unwrap_or(0);
                        if cov == 0 {
                            continue;
                        }
                        blend_coverage(rgb, glyph_x + col as i32, gy, color, cov);
                    }
                }
            }
            pen_x += metrics.advance_width;
        }
    }

    /// Parçacığın kapladığı alanı (x, y, genişlik, yükseklik) döndürür.
    pub fn bounds(&mut self, w: &Widget, v: &Values) -> (i16, i16, u16, u16) {
        let size = clamped_size(w.size);
        match w.kind {
            WidgetKind::BatteryBar => (w.x, w.y, 40, (size / 2).max(1)),
            WidgetKind::Image => {
                // Yükseklik = size; genişlik en-boy oranını korur.
                let width = match self.cached_image(&w.text) {
                    Ok(img) if img.height() > 0 => {
                        let width = (size as u64 * img.width() as u64 + img.height() as u64 / 2)
                            / img.height() as u64;
                        width.min(u16::MAX as u64).max(1) as u16
                    }
                    _ => size,
                };
                (w.x, w.y, width, size)
            }
            _ => {
                let text = widget_text(w, v);
                (w.x, w.y, self.text_width(&text, size), size)
            }
        }
    }

    /// Tasarımı canlı değerlerle çizer.
    pub fn render(&mut self, d: &Design, v: &Values) -> Rendered {
        let mut warnings: Vec<String> = Vec::new();
        let mut rgb = vec![0u8; (SCREEN_W * SCREEN_H * 3) as usize];
        fill_rect(&mut rgb, 0, 0, SCREEN_W, SCREEN_H, d.background.color);

        if let Some(path) = d.background.image.as_deref().filter(|s| !s.is_empty()) {
            match self.cached_image(path) {
                Ok(img) => draw_scaled_image(
                    &mut rgb,
                    img,
                    0,
                    0,
                    SCREEN_W,
                    SCREEN_H,
                    d.background.fit,
                    d.background.zoom,
                    d.background.offset_x as i32,
                    d.background.offset_y as i32,
                ),
                Err(e) => warnings.push(format!("Arka plan resmi kullanılamadı: {e}")),
            }
        }

        for w in &d.widgets {
            let size = clamped_size(w.size);
            match w.kind {
                WidgetKind::BatteryBar => {
                    let h = (size / 2).max(1) as i32;
                    let x = w.x as i32;
                    let y = w.y as i32;
                    // Çerçeve (40 × size/2)
                    fill_rect(&mut rgb, x, y, 40, 1, w.color);
                    fill_rect(&mut rgb, x, y + h - 1, 40, 1, w.color);
                    fill_rect(&mut rgb, x, y, 1, h, w.color);
                    fill_rect(&mut rgb, x + 39, y, 1, h, w.color);
                    // Dolgu
                    if h > 2 {
                        let pct = v.battery.map(|b| b.min(100) as u32).unwrap_or(0);
                        let fill_w = 38u32 * pct / 100;
                        if fill_w > 0 {
                            fill_rect(&mut rgb, x + 1, y + 1, fill_w as i32, h - 2, w.color);
                        }
                    }
                }
                WidgetKind::Image => {
                    let (bx, by, bw, bh) = self.bounds(w, v);
                    match self.cached_image(&w.text) {
                        Ok(img) => draw_scaled_image(
                            &mut rgb,
                            img,
                            bx as i32,
                            by as i32,
                            bw.max(1) as i32,
                            bh.max(1) as i32,
                            Fit::Stretch,
                            100,
                            0,
                            0,
                        ),
                        Err(e) => {
                            warnings.push(format!("Widget resmi kullanılamadı '{}': {e}", w.text))
                        }
                    }
                }
                _ => {
                    let text = widget_text(w, v);
                    self.draw_text(&mut rgb, &text, w.x, w.y, size, w.color);
                }
            }
        }

        Rendered { rgb, warnings }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Background, Design};

    fn values() -> Values {
        Values {
            battery: Some(87),
            dpi: Some(1600),
            profile: "Varsayılan".into(),
            date: (2026, 12, 14),
        }
    }

    #[test]
    fn render_fills_background() {
        let mut r = Renderer::new().unwrap();
        let d = Design {
            background: Background {
                color: [10, 20, 30],
                ..Background::default()
            },
            ..Design::default()
        };
        let out = r.render(&d, &values());
        assert_eq!(out.rgb.len(), 128 * 128 * 3);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert!(out.rgb.chunks(3).all(|p| p == [10, 20, 30].as_slice()));
    }

    #[test]
    fn widgets_clip_outside_screen() {
        let mut r = Renderer::new().unwrap();
        let mk = |kind: WidgetKind, x: i16, text: &str| Widget {
            kind,
            x,
            y: 10,
            size: 16,
            color: [255, 255, 255],
            text: text.into(),
        };
        let d = Design {
            widgets: vec![
                mk(WidgetKind::Text, -100, "Merhaba"),
                mk(WidgetKind::BatteryPercent, 200, ""),
                mk(WidgetKind::BatteryBar, -100, ""),
                mk(WidgetKind::Text, 200, "Dışarıda"),
            ],
            ..Design::default()
        };
        // Panik yok; alanlar da sorunsuz hesaplanır.
        for w in &d.widgets {
            let (x, _, _, _) = r.bounds(w, &values());
            assert_eq!(x, w.x);
        }
        let out = r.render(&d, &values());
        assert_eq!(out.rgb.len(), 128 * 128 * 3);
    }

    #[test]
    fn unknown_battery_draws_dashes() {
        let mut r = Renderer::new().unwrap();
        let v = Values {
            battery: None,
            ..values()
        };
        let d = Design {
            widgets: vec![Widget {
                kind: WidgetKind::BatteryPercent,
                x: 10,
                y: 10,
                size: 16,
                color: [255, 255, 255],
                text: String::new(),
            }],
            ..Design::default()
        };
        let out = r.render(&d, &v);
        // "--" çizilmeli: arka plandan farklı pikseller olmalı.
        assert!(out.rgb.chunks(3).any(|p| p.iter().any(|&c| c != 0)));
    }

    #[test]
    fn missing_image_warns_and_uses_color() {
        let mut r = Renderer::new().unwrap();
        let missing =
            std::env::temp_dir().join(format!("apex-screen-yok-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&missing);
        let d = Design {
            background: Background {
                color: [1, 2, 3],
                image: Some(missing.to_string_lossy().into_owned()),
                ..Background::default()
            },
            ..Design::default()
        };
        let out = r.render(&d, &values());
        assert!(!out.warnings.is_empty(), "uyarı bekleniyordu");
        assert!(
            out.warnings.iter().any(|m| m.contains("kullanılamadı")),
            "{:?}",
            out.warnings
        );
        assert!(out.rgb.chunks(3).all(|p| p == [1, 2, 3].as_slice()));
    }
}

#[cfg(test)]
mod baseline_tests {
    use super::*;
    use crate::design::Design;

    #[test]
    fn descender_goes_below_baseline() {
        let mut r = Renderer::new().unwrap();
        let v = Values::default();
        let mut lowest = |text: &str| {
            let d = Design {
                widgets: vec![Widget {
                    x: 4,
                    y: 4,
                    size: 40,
                    text: text.into(),
                    ..Widget::default()
                }],
                ..Design::default()
            };
            let rgb = r.render(&d, &v).rgb;
            (0..128)
                .rev()
                .find(|y| rgb[y * 128 * 3..(y + 1) * 128 * 3].iter().any(|&c| c != 0))
                .unwrap()
        };
        let flat = lowest("x");
        let descender = lowest("p");
        assert!(
            descender > flat + 4,
            "x alt sınırı {flat}, p alt sınırı {descender}"
        );
    }
}
