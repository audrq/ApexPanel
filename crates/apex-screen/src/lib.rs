//! 128×128 stand ekranı için ortak çizim crate'i.
//!
//! Tasarım (`Design`) arka plan ve parçacıklardan oluşur; `Renderer` bunu
//! canlı değerlerle (`Values`) RGB piksel arabelleğine çevirir. `load`
//! resim ve GIF dosyalarını güvenli sınırlarla okur.

pub mod design;
pub mod load;
pub mod place;
pub mod render;

pub use design::{Background, Design, Fit, Values, Widget, WidgetKind};
pub use load::{
    analyze_gif, count_gif_frames, decimate_frames, decimated_stats, duration_ms_for,
    duration_ms_for_rgb, duration_ms_from_source, estimate_duration_ms, image_dimensions, load_gif,
    load_gif_first, load_image, GifAnalysis, GifQuality,
};
pub use place::{
    clamp_offset, clamp_offset_pair, clamp_zoom, project_source_rect, ZOOM_MAX, ZOOM_MIN,
};
pub use render::{cached_dimensions, render_placed, Rendered, Renderer};

/// Ekran genişliği (piksel).
pub const SCREEN_WIDTH: u16 = 128;
/// Ekran yüksekliği (piksel).
pub const SCREEN_HEIGHT: u16 = 128;
