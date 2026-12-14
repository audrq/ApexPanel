//! Serde ile okunan tasarım tipleri (kebab-case alan adları, hepsi varsayılanlı).

use serde::{Deserialize, Serialize};

/// Bir ekran tasarımı: ad, arka plan ve parçacıklar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct Design {
    pub name: String,
    pub background: Background,
    pub widgets: Vec<Widget>,
}

/// Arka plan: düz renk ve istenirse üzerine resim.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct Background {
    pub color: [u8; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub fit: Fit,
    /// Yüzde: 100..=800 (çizimde kırpılır).
    pub zoom: u16,
    pub offset_x: i16,
    pub offset_y: i16,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            color: [0, 0, 0],
            image: None,
            fit: Fit::Contain,
            zoom: 100,
            offset_x: 0,
            offset_y: 0,
        }
    }
}

/// Resim yerleştirme biçimi.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    /// Oranı koru, tamamı sığsın (boşluklar arka plan rengi).
    #[default]
    Contain,
    /// Oranı koru, tamamını doldur (taşan kırpılır).
    Cover,
    /// Alanı tam doldur (oran bozulabilir).
    Stretch,
}

/// Ekrana yerleştirilen tek parça.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "kebab-case", default)]
pub struct Widget {
    pub kind: WidgetKind,
    pub x: i16,
    pub y: i16,
    /// Piksel: 8..=96 (çizimde kırpılır). Resim parçacığında yükseklik.
    pub size: u8,
    pub color: [u8; 3],
    /// Text: metin, Image: dosya yolu.
    pub text: String,
}

impl Default for Widget {
    fn default() -> Self {
        Self {
            kind: WidgetKind::Text,
            x: 0,
            y: 0,
            size: 16,
            color: [255, 255, 255],
            text: String::new(),
        }
    }
}

/// Parçacık türü.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetKind {
    BatteryPercent,
    BatteryBar,
    Dpi,
    Profile,
    Date,
    #[default]
    Text,
    Image,
}

/// Çizim anında kullanılan canlı değerler.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct Values {
    pub battery: Option<u8>,
    pub dpi: Option<u32>,
    pub profile: String,
    /// (yıl, ay, gün)
    pub date: (u16, u8, u8),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_toml_roundtrip() {
        let design = Design {
            name: "Ana pano".into(),
            background: Background {
                color: [10, 20, 30],
                image: Some(r"C:\resimler\arka.png".into()),
                fit: Fit::Cover,
                zoom: 150,
                offset_x: -5,
                offset_y: 12,
            },
            widgets: vec![
                Widget {
                    kind: WidgetKind::BatteryPercent,
                    x: 8,
                    y: 10,
                    size: 16,
                    color: [255, 255, 255],
                    text: String::new(),
                },
                Widget {
                    kind: WidgetKind::BatteryBar,
                    x: 8,
                    y: 32,
                    size: 20,
                    color: [0, 255, 0],
                    text: String::new(),
                },
                Widget {
                    kind: WidgetKind::Text,
                    x: 8,
                    y: 60,
                    size: 12,
                    color: [200, 200, 200],
                    text: "Merhaba".into(),
                },
                Widget {
                    kind: WidgetKind::Image,
                    x: 40,
                    y: 80,
                    size: 40,
                    color: [255, 255, 255],
                    text: r"C:\resimler\logo.png".into(),
                },
            ],
        };
        let text = toml::to_string_pretty(&design).unwrap();
        // Kebab-case anahtarlar kullanılmalı.
        assert!(text.contains("battery-percent"), "{text}");
        assert!(text.contains("offset-x"), "{text}");
        let back: Design = toml::from_str(&text).unwrap();
        assert_eq!(back, design);

        // Eksik alanlar varsayılanlardan gelir; zoom 100 olmalı.
        let empty: Design = toml::from_str("").unwrap();
        assert_eq!(empty.background.zoom, 100);
        assert_eq!(empty.background.fit, Fit::Contain);
        let partial: Design =
            toml::from_str("[background]\ncolor = [1, 2, 3]\n[[widgets]]\nkind = \"dpi\"\n")
                .unwrap();
        assert_eq!(partial.background.color, [1, 2, 3]);
        assert_eq!(partial.background.zoom, 100);
        assert_eq!(partial.widgets.len(), 1);
        assert_eq!(partial.widgets[0].kind, WidgetKind::Dpi);
        assert_eq!(partial.widgets[0].size, 16);
    }
}
