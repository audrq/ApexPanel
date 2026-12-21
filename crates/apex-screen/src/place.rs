//! Yerleştirme kuralları (saf): 128×128 ekrana sığdırma, yakınlaştırma ve kaydırma sınırları.
//! Çizim (`render.rs`) ve GIF kareleri (`load.rs`) aynı ölçek formülünü buradan alır.

use crate::design::Fit;
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use apex_proto::screen::Rect;

/// Yakınlaştırma yüzdesi sınırları.
pub const ZOOM_MIN: u16 = 100;
pub const ZOOM_MAX: u16 = 800;
/// Kaydırmanın iletimde kabul edilen en büyük değeri (ekran pikseli).
pub const OFFSET_LIMIT: i16 = 4096;
/// Contain'de resmin ekranda en az görünür kalması gereken piksel.
pub const KEEP_VISIBLE: i64 = 16;

pub fn clamp_zoom(zoom: u16) -> u16 {
    zoom.clamp(ZOOM_MIN, ZOOM_MAX)
}

/// İletimde kaydırmayı makul aralığa kırpar.
pub fn clamp_offset_pair(x: i16, y: i16) -> (i16, i16) {
    (
        x.clamp(-OFFSET_LIMIT, OFFSET_LIMIT),
        y.clamp(-OFFSET_LIMIT, OFFSET_LIMIT),
    )
}

/// Verilen alan içinde sığdırma ve yakınlaştırmayla oluşan ölçeklenmiş boyut.
pub fn scaled_size_in(
    area_w: i32,
    area_h: i32,
    src_w: i64,
    src_h: i64,
    fit: Fit,
    zoom_percent: u16,
) -> (i64, i64) {
    if src_w <= 0 || src_h <= 0 || area_w <= 0 || area_h <= 0 {
        return (0, 0);
    }
    let zoom = f64::from(clamp_zoom(zoom_percent)) / 100.0;
    let (scale_x, scale_y) = match fit {
        Fit::Stretch => (area_w as f64 / src_w as f64, area_h as f64 / src_h as f64),
        Fit::Contain => {
            let s = (area_w as f64 / src_w as f64).min(area_h as f64 / src_h as f64);
            (s, s)
        }
        Fit::Cover => {
            let s = (area_w as f64 / src_w as f64).max(area_h as f64 / src_h as f64);
            (s, s)
        }
    };
    let scaled_w = ((src_w as f64 * scale_x * zoom).round() as i64).max(1);
    let scaled_h = ((src_h as f64 * scale_y * zoom).round() as i64).max(1);
    (scaled_w, scaled_h)
}

/// Kaydırmayı sığdırma/zoom sınırlarına çeker: Cover (ve Stretch) resim ekranı hep
/// tümüyle kaplar; Contain'de resmin en az 16 px'i ekranda kalır.
pub fn clamp_offset(
    src_w: u32,
    src_h: u32,
    fit: Fit,
    zoom_percent: u16,
    offset_x: i16,
    offset_y: i16,
) -> (i16, i16) {
    if src_w == 0 || src_h == 0 {
        return (0, 0);
    }
    let (sw, sh) = scaled_size_in(
        i32::from(SCREEN_WIDTH),
        i32::from(SCREEN_HEIGHT),
        i64::from(src_w),
        i64::from(src_h),
        fit,
        zoom_percent,
    );
    let cover = !matches!(fit, Fit::Contain);
    let axis = |scaled: i64, off: i16| -> i16 {
        let area = i64::from(SCREEN_WIDTH);
        let base = (area - scaled) / 2;
        let (low, high) = if cover {
            (area - scaled - base, -base)
        } else {
            let keep = KEEP_VISIBLE.min(scaled);
            (keep - scaled - base, area - keep - base)
        };
        i64::from(off)
            .clamp(low, high)
            .clamp(i64::from(-OFFSET_LIMIT), i64::from(OFFSET_LIMIT)) as i16
    };
    (axis(sw, offset_x), axis(sh, offset_y))
}

/// Kaynak piksel dikdörtgenini `draw_image` formülüyle 128×128 ekrana yansıtır; görünür
/// parça yoksa `None`. Süre tahmini tüm kareleri yeniden çözmeden bu yolla güncellenir.
pub fn project_source_rect(
    rect: Rect,
    src_w: u32,
    src_h: u32,
    fit: Fit,
    zoom_percent: u16,
    offset_x: i16,
    offset_y: i16,
) -> Option<Rect> {
    if src_w == 0 || src_h == 0 || rect.left >= rect.right || rect.top >= rect.bottom {
        return None;
    }
    let area_w = i64::from(SCREEN_WIDTH);
    let area_h = i64::from(SCREEN_HEIGHT);
    let (scaled_w, scaled_h) = scaled_size_in(
        i32::from(SCREEN_WIDTH),
        i32::from(SCREEN_HEIGHT),
        i64::from(src_w),
        i64::from(src_h),
        fit,
        zoom_percent,
    );
    let origin_x = (area_w - scaled_w) / 2 + i64::from(offset_x);
    let origin_y = (area_h - scaled_h) / 2 + i64::from(offset_y);
    let (left, top, right, bottom) = (
        i64::from(rect.left),
        i64::from(rect.top),
        i64::from(rect.right),
        i64::from(rect.bottom),
    );
    let (mut min_x, mut min_y) = (area_w, area_h);
    let (mut max_x, mut max_y) = (0i64, 0i64);
    let mut any = false;
    let x0 = origin_x.max(0);
    let x1 = (origin_x + scaled_w).min(area_w);
    let y0 = origin_y.max(0);
    let y1 = (origin_y + scaled_h).min(area_h);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    for dy in y0..y1 {
        let sy = (dy - origin_y) * i64::from(src_h) / scaled_h;
        if sy < top || sy >= bottom {
            continue;
        }
        for dx in x0..x1 {
            let sx = (dx - origin_x) * i64::from(src_w) / scaled_w;
            if sx >= left && sx < right {
                min_x = min_x.min(dx);
                min_y = min_y.min(dy);
                max_x = max_x.max(dx + 1);
                max_y = max_y.max(dy + 1);
                any = true;
            }
        }
    }
    any.then_some(Rect {
        left: min_x as u16,
        top: min_y as u16,
        right: max_x as u16,
        bottom: max_y as u16,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_always_fills_screen() {
        // 128×128 tam kare: %100'de kaydırma yok.
        assert_eq!(clamp_offset(128, 128, Fit::Cover, 100, 100, -100), (0, 0));
        // 200×128 yatay: x'te ±36 px pay var, y'de yok.
        assert_eq!(
            clamp_offset(200, 128, Fit::Cover, 100, 100, -100),
            (36, 0)
        );
        assert_eq!(
            clamp_offset(200, 128, Fit::Cover, 100, -100, 100),
            (-36, 0)
        );
        // %200'de x ±136, y ±64.
        assert_eq!(
            clamp_offset(200, 128, Fit::Cover, 200, 1000, -1000),
            (136, -64)
        );
        // Sınırlar içindeki değer değişmez.
        assert_eq!(clamp_offset(200, 128, Fit::Cover, 100, 10, 0), (10, 0));
    }

    #[test]
    fn contain_keeps_at_least_16px_visible() {
        // 128×128: 16 px görünür kalacak biçimde ±112 px kaydırılabilir.
        assert_eq!(
            clamp_offset(128, 128, Fit::Contain, 100, 1000, -1000),
            (112, -112)
        );
        // 64×64 Contain'de 128×128'e büyütülür: yine ±112 px.
        assert_eq!(
            clamp_offset(64, 64, Fit::Contain, 100, 1000, -1000),
            (112, -112)
        );
        // 128×8 (y'de 8 px görünür): y ±60 px (en az 8 px kalır).
        assert_eq!(
            clamp_offset(128, 8, Fit::Contain, 100, 0, 1000),
            (0, 60)
        );
        // %200 (256 px): ±176 px.
        assert_eq!(
            clamp_offset(128, 128, Fit::Contain, 200, 200, -200),
            (176, -176)
        );
        // Sınırlar içindeki değer değişmez.
        assert_eq!(clamp_offset(128, 128, Fit::Contain, 100, 20, -30), (20, -30));
    }

    #[test]
    fn offset_limit_matches_hub_clamp() {
        // 1024×50 panoramik Cover %400'de geometrik sınır ±5179'dur; hub 4096'ya kırpar.
        assert_eq!(
            clamp_offset(1024, 50, Fit::Cover, 400, 10_000, -10_000),
            (OFFSET_LIMIT, -192)
        );
    }

    #[test]
    fn source_rect_projects_like_draw_image() {
        // 2×1 tam kaynak Contain %100'de genişliği kaplar, yüksekliği ~ortada kalır.
        let full = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        };
        let small = project_source_rect(full, 2, 1, Fit::Contain, 100, 0, 0).unwrap();
        assert_eq!(
            small,
            Rect {
                left: 0,
                top: 32,
                right: 128,
                bottom: 96,
            }
        );
        // %200'de 256×128'e büyür ve ekranı tamamen doldurur.
        let large = project_source_rect(full, 2, 1, Fit::Contain, 200, 0, 0).unwrap();
        assert_eq!(large, Rect::FULL);
        // Tamamen ekran dışına itilen içerik görünmez.
        assert_eq!(
            project_source_rect(full, 2, 1, Fit::Cover, 100, 30_000, 0),
            None
        );
    }

    #[test]
    fn source_rect_clips_to_drawn_pixels() {
        let full = Rect {
            left: 0,
            top: 0,
            right: 64,
            bottom: 64,
        };
        // 64×64 kaynak %100'de 128×128'e büyür; (1,0) kaydırmada ekranda x=1..128 çizilir.
        let r = project_source_rect(full, 64, 64, Fit::Contain, 100, 1, 0).unwrap();
        assert_eq!(
            r,
            Rect {
                left: 1,
                top: 0,
                right: 128,
                bottom: 128,
            }
        );
        // Dikeyde de siyah kenar pikselleri kaynak içeriği sayılmaz.
        let r = project_source_rect(
            Rect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 1,
            },
            64,
            64,
            Fit::Contain,
            100,
            0,
            1,
        )
        .unwrap();
        assert_eq!(r.top, 1);
        // Kaynak kenarından yalnız sol yarı: görünen kısım çizilen alanla başlar.
        let half = Rect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        };
        let r = project_source_rect(half, 2, 1, Fit::Contain, 100, 1, 0).unwrap();
        assert_eq!(
            r,
            Rect {
                left: 1,
                top: 32,
                right: 65,
                bottom: 96,
            }
        );
    }

    #[test]
    fn clamping_keeps_image_on_screen() {
        for fit in [Fit::Cover, Fit::Contain] {
            for zoom in [100u16, 150, 200, 400] {
                for off in [-30000i16, -500, 0, 500, 30000] {
                    let (x, y) = clamp_offset(200, 100, fit, zoom, off, off);
                    let (sw, sh) = scaled_size_in(128, 128, 200, 100, fit, zoom);
                    let ox = (128 - sw) / 2 + i64::from(x);
                    let oy = (128 - sh) / 2 + i64::from(y);
                    if fit == Fit::Cover {
                        assert!(ox <= 0 && ox + sw >= 128, "{fit:?} z{zoom} x{x}");
                        assert!(oy <= 0 && oy + sh >= 128, "{fit:?} z{zoom} y{y}");
                    } else {
                        let keep = KEEP_VISIBLE.min(sw);
                        assert!(ox + sw >= keep && ox <= 128 - keep, "{fit:?} z{zoom} x{x}");
                        let keep = KEEP_VISIBLE.min(sh);
                        assert!(oy + sh >= keep && oy <= 128 - keep, "{fit:?} z{zoom} y{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn zoom_and_offset_pair_clamp() {
        assert_eq!(clamp_zoom(0), 100);
        assert_eq!(clamp_zoom(999), 800);
        assert_eq!(clamp_zoom(250), 250);
        assert_eq!(clamp_offset_pair(30000, -30000), (4096, -4096));
        assert_eq!(clamp_offset_pair(-7, 8), (-7, 8));
    }
}
