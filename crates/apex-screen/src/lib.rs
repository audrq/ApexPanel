//! 128×128 stand ekranı için ortak çizim crate'i.
//!
//! Tasarım (`Design`) arka plan ve parçacıklardan oluşur; `Renderer` bunu
//! canlı değerlerle (`Values`) RGB piksel arabelleğine çevirir. `load`
//! resim ve GIF dosyalarını güvenli sınırlarla okur.

pub mod design;
pub mod load;
pub mod render;

pub use design::{Background, Design, Fit, Values, Widget, WidgetKind};
pub use load::{load_gif, load_image};
pub use render::{Rendered, Renderer};

/// Ekran genişliği (piksel).
pub const SCREEN_WIDTH: u16 = 128;
/// Ekran yüksekliği (piksel).
pub const SCREEN_HEIGHT: u16 = 128;
