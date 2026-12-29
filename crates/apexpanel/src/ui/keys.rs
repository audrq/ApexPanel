//! "Tuşlar" sayfasının arayüzden bağımsız mantığı: seçenek listeleri ↔ 4 baytlık tuş kodu,
//! kodun Türkçe adı, HID klavye kullanım kodu adları ve Slint klavye olayından HID koduna
//! çeviri. G/Ç ve Slint yok; birim testlidir.

use apex_proto::keys::{
    code_to_hex, is_supported, parse_code_hex, DpiFn, KeyAction, MouseButton, LEFT_CLICK, USER_KEYS,
};

/// Sayfadaki 6 atanabilir tuşun adı (matris indeksi 0–5 sırasıyla).
pub const ROW_TITLES: [&str; USER_KEYS] = [
    "Sol tuş",
    "Sağ tuş",
    "Orta tuş",
    "İleri yan tuş",
    "Geri yan tuş",
    "DPI tuşu",
];

pub fn row_title(i: usize) -> &'static str {
    const EN: [&str; USER_KEYS] = [
        "Left button",
        "Right button",
        "Middle button",
        "Forward side button",
        "Back side button",
        "DPI button",
    ];
    const ZH: [&str; USER_KEYS] = [
        "鼠标左键",
        "鼠标右键",
        "滚轮中键",
        "前进侧键",
        "后退侧键",
        "DPI 按键",
    ];
    match crate::i18n::locale() {
        crate::i18n::Locale::En => EN.get(i).copied().unwrap_or(""),
        crate::i18n::Locale::ZhCn => ZH.get(i).copied().unwrap_or(""),
        crate::i18n::Locale::Tr => ROW_TITLES.get(i).copied().unwrap_or(""),
    }
}

/// Tuş adının altındaki kısa açıklama (boşsa gösterilmez).
pub const ROW_HINTS: [&str; USER_KEYS] = ["", "", "tekerlek tıkı", "", "", ""];

pub fn row_hint(i: usize) -> &'static str {
    if i == 2 {
        crate::i18n::pick("wheel click", "滚轮按下", ROW_HINTS[2])
    } else {
        ""
    }
}

/// Fabrika matrisinin ilk 6 girişi (`docs/protocol.md`): sol, sağ, orta, ileri, geri, DPI döngüsü.
pub const DEFAULT_MATRIX: [[u8; 4]; USER_KEYS] = [
    [0x01, 0x00, 0xF0, 0x00],
    [0x01, 0x00, 0xF1, 0x00],
    [0x01, 0x00, 0xF2, 0x00],
    [0x01, 0x00, 0xF4, 0x00],
    [0x01, 0x00, 0xF3, 0x00],
    [0x14, 0x00, 0x00, 0x00],
];

/// Atama türü (açılır listenin ilk seviyesi). Sıra, arayüzdeki tür listesinin sırasıdır.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Disabled,
    Mouse,
    Wheel,
    Dpi,
    Keyboard,
    Media,
    /// Menüde olmayan kod (makro, tanınmayan kod...). Yalnızca okunduğunda gösterilir, seçilemez.
    Other,
}

impl Kind {
    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(i: i32) -> Option<Kind> {
        Some(match i {
            0 => Kind::Disabled,
            1 => Kind::Mouse,
            2 => Kind::Wheel,
            3 => Kind::Dpi,
            4 => Kind::Keyboard,
            5 => Kind::Media,
            6 => Kind::Other,
            _ => return None,
        })
    }
}

/// Tür listesi (seçilebilir olanlar).
pub const KIND_LABELS: [&str; 6] = [
    "Devre dışı",
    "Fare tuşu",
    "Tekerlek",
    "DPI",
    "Klavye",
    "Medya ve Windows",
];
/// Listede yalnızca menüde olmayan bir kod okunduğunda gösterilen yedinci giriş.
pub const OTHER_LABEL: &str = "Diğer (değiştirilmeyen kod)";

pub fn kind_labels() -> [&'static str; 6] {
    match crate::i18n::locale() {
        crate::i18n::Locale::En => [
            "Disabled",
            "Mouse button",
            "Scroll wheel",
            "DPI",
            "Keyboard",
            "Media & Windows",
        ],
        crate::i18n::Locale::ZhCn => [
            "禁用",
            "鼠标按键",
            "滚轮滚动",
            "DPI 调节",
            "键盘组合键",
            "多媒体与系统",
        ],
        crate::i18n::Locale::Tr => KIND_LABELS,
    }
}

pub fn other_label() -> &'static str {
    crate::i18n::pick(
        "Other (preserved code)",
        "其他（保留原键值）",
        OTHER_LABEL,
    )
}

const MOUSE_ITEMS: [((&str, &str, &str), KeyAction); 5] = [
    (("Left Click", "左键点击", "Sol tık"), KeyAction::Mouse(MouseButton::Left)),
    (("Right Click", "右键点击", "Sağ tık"), KeyAction::Mouse(MouseButton::Right)),
    (("Middle Click", "中键点击", "Orta tık"), KeyAction::Mouse(MouseButton::Middle)),
    (("Back", "后退", "Geri"), KeyAction::Mouse(MouseButton::Back)),
    (("Forward", "前进", "İleri"), KeyAction::Mouse(MouseButton::Forward)),
];
const WHEEL_ITEMS: [((&str, &str, &str), KeyAction); 2] = [
    (("Scroll Up", "向上滚动", "Yukarı kaydır"), KeyAction::WheelUp),
    (("Scroll Down", "向下滚动", "Aşağı kaydır"), KeyAction::WheelDown),
];
const DPI_ITEMS: [((&str, &str, &str), KeyAction); 4] = [
    (("DPI Cycle", "DPI 循环切换", "DPI döngüsü"), KeyAction::Dpi(DpiFn::Loop)),
    (("DPI Up", "DPI 增大", "DPI artır"), KeyAction::Dpi(DpiFn::Up)),
    (("DPI Down", "DPI 减小", "DPI azalt"), KeyAction::Dpi(DpiFn::Down)),
    (("Sniper DPI", "狙击临时 DPI", "Geçici DPI"), KeyAction::Dpi(DpiFn::Sniper)),
];
const MEDIA_ITEMS: [((&str, &str, &str), [u8; 4]); 20] = [
    (("Play/Pause", "播放/暂停", "Oynat/Duraklat"), [3, 205, 0, 0]),
    (("Stop", "停止", "Durdur"), [3, 183, 0, 0]),
    (("Previous Track", "上一曲", "Önceki parça"), [3, 182, 0, 0]),
    (("Next Track", "下一曲", "Sonraki parça"), [3, 181, 0, 0]),
    (("Mute", "静音", "Sessiz"), [3, 226, 0, 0]),
    (("Volume Up", "音量 +", "Ses artır"), [3, 233, 0, 0]),
    (("Volume Down", "音量 -", "Ses azalt"), [3, 234, 0, 0]),
    (("Calculator", "计算器", "Hesap makinesi"), [3, 0x92, 0x01, 0]),
    (("Mail", "邮件", "Posta"), [3, 0x8A, 0x01, 0]),
    (("This PC", "此电脑", "Bilgisayarım"), [3, 0x94, 0x01, 0]),
    (("Search", "搜索", "Ara"), [3, 0x21, 0x02, 0]),
    (("Browser Home", "浏览器主页", "Tarayıcı giriş"), [3, 0x23, 0x02, 0]),
    (("Browser Back", "浏览器后退", "Tarayıcı geri"), [3, 0x24, 0x02, 0]),
    (("Refresh", "刷新", "Yenile"), [3, 0x27, 0x02, 0]),
    (("Brightness Down", "亮度 -", "Parlaklık azalt"), [3, 112, 0, 0]),
    (("Brightness Up", "亮度 +", "Parlaklık artır"), [3, 111, 0, 0]),
    (("Win+E", "Win+E", "Win+E"), [0, 0, 227, 8]),
    (("Win+Tab", "Win+Tab", "Win+Tab"), [0, 0, 227, 43]),
    (("Win+D", "Win+D", "Win+D"), [0, 0, 227, 7]),
    (
        ("Lock Screen (Win+L)", "锁定屏幕 (Win+L)", "Ekranı kilitle (Win+L)"),
        [0, 0, 227, 15],
    ),
];

pub const MODIFIERS: [(&str, u8); 5] = [
    ("Yok", 0),
    ("Ctrl", 224),
    ("Shift", 225),
    ("Alt", 226),
    ("Win", 227),
];

fn pick3((en, zh, tr): (&'static str, &'static str, &'static str)) -> &'static str {
    crate::i18n::pick(en, zh, tr)
}

fn actions(items: &[((&'static str, &'static str, &'static str), KeyAction)]) -> Vec<(&'static str, [u8; 4])> {
    items.iter().map(|(n, a)| (pick3(*n), a.to_bytes())).collect()
}

fn items(kind: Kind) -> Vec<(&'static str, [u8; 4])> {
    match kind {
        Kind::Mouse => actions(&MOUSE_ITEMS),
        Kind::Wheel => actions(&WHEEL_ITEMS),
        Kind::Dpi => actions(&DPI_ITEMS),
        Kind::Media => MEDIA_ITEMS.iter().map(|(n, c)| (pick3(*n), *c)).collect(),
        Kind::Disabled | Kind::Keyboard | Kind::Other => Vec::new(),
    }
}

pub fn sub_labels(kind: Kind) -> Vec<&'static str> {
    items(kind).into_iter().map(|(n, _)| n).collect()
}

pub fn modifier_labels() -> Vec<&'static str> {
    let none = crate::i18n::pick("None", "无", "Yok");
    vec![none, "Ctrl", "Shift", "Alt", "Win"]
}

/// Kodun türü. Menüdeki hazır girişler (Win kısayolları dahil) klavye sayılmaz; menüde olmayan
/// tüketici kodları ve tanınmayan kodlar `Other`.
pub fn kind_of(code: [u8; 4]) -> Kind {
    for kind in [Kind::Mouse, Kind::Wheel, Kind::Dpi, Kind::Media] {
        if items(kind).iter().any(|(_, c)| *c == code) {
            return kind;
        }
    }
    match KeyAction::from_bytes(code) {
        KeyAction::Disabled => Kind::Disabled,
        KeyAction::Key { .. } => Kind::Keyboard,
        _ => Kind::Other,
    }
}

/// Satırın arayüzde gösterilen türü: "Klavye" seçilmiş ama tuş yakalanmamış satırın kodu
/// `[0;4]` (devre dışı) olduğundan `pending` iken tür Klavye görünür.
pub fn display_kind(code: [u8; 4], pending: bool) -> Kind {
    match kind_of(code) {
        Kind::Disabled if pending => Kind::Keyboard,
        k => k,
    }
}

/// Kodun türünün alt listesindeki sırası; alt listesi olmayan türlerde 0.
pub fn sub_index(code: [u8; 4]) -> i32 {
    items(kind_of(code))
        .iter()
        .position(|(_, c)| *c == code)
        .map_or(0, |i| i as i32)
}

/// Türün `sub`. alt seçeneğinin kodu. Devre dışı için `[0;4]`; Klavye ve Diğer için `None`
/// (klavye kodu tuş yakalanınca oluşur, Diğer seçilemez).
pub fn code_for(kind: Kind, sub: i32) -> Option<[u8; 4]> {
    match kind {
        Kind::Disabled => Some([0; 4]),
        Kind::Keyboard | Kind::Other => None,
        _ => items(kind).get(usize::try_from(sub).ok()?).map(|(_, c)| *c),
    }
}

/// Klavye kodunun alanları (değiştirici HID kodu, tuş, ikinci tuş); klavye kodu değilse sıfırlar.
pub fn key_fields(code: [u8; 4]) -> (u8, u8, u8) {
    match KeyAction::from_bytes(code) {
        KeyAction::Key {
            modifier,
            key,
            key2,
        } => (modifier, key, key2),
        _ => (0, 0, 0),
    }
}

/// Değiştirici HID kodunun `MODIFIERS` içindeki sırası.
pub fn modifier_index(modifier: u8) -> i32 {
    MODIFIERS
        .iter()
        .position(|(_, m)| *m == modifier)
        .map_or(0, |i| i as i32)
}

/// Verilen alanlardan klavye kodu.
pub fn key_code(modifier: u8, key: u8, key2: u8) -> [u8; 4] {
    KeyAction::Key {
        modifier,
        key,
        key2,
    }
    .to_bytes()
}

/// HID klavye kullanım kodunun adı; tabloda yoksa "Tuş N"; 0 için boş metin.
pub fn hid_name(code: u8) -> String {
    use crate::i18n::{locale, pick, Locale};
    let s = match code {
        0 => return String::new(),
        4..=29 => return char::from(b'A' + (code - 4)).to_string(),
        30..=38 => return char::from(b'1' + (code - 30)).to_string(),
        39 => "0",
        40 => "Enter",
        41 => "Esc",
        42 => pick("Backspace", "退格", "Geri sil"),
        43 => "Tab",
        44 => pick("Space", "空格", "Boşluk"),
        45 => "-",
        46 => "=",
        47 => "[",
        48 => "]",
        49 => "\\",
        50 => "#",
        51 => ";",
        52 => "'",
        53 => "`",
        54 => ",",
        55 => ".",
        56 => "/",
        57 => "Caps Lock",
        58..=69 => return format!("F{}", code - 57),
        70 => "Print Screen",
        71 => "Scroll Lock",
        72 => "Pause",
        73 => "Insert",
        74 => "Home",
        75 => "Page Up",
        76 => "Delete",
        77 => "End",
        78 => "Page Down",
        79 => pick("Right Arrow", "右方向键", "Sağ ok"),
        80 => pick("Left Arrow", "左方向键", "Sol ok"),
        81 => pick("Down Arrow", "下方向键", "Aşağı ok"),
        82 => pick("Up Arrow", "上方向键", "Yukarı ok"),
        83 => "Num Lock",
        84 => "Num /",
        85 => "Num *",
        86 => "Num -",
        87 => "Num +",
        88 => "Num Enter",
        89..=97 => return format!("Num {}", code - 88),
        98 => "Num 0",
        99 => "Num .",
        104..=115 => return format!("F{}", code - 91),
        224 | 228 => "Ctrl",
        225 | 229 => "Shift",
        226 | 230 => "Alt",
        227 | 231 => "Win",
        _ => {
            return match locale() {
                Locale::En => format!("Key {code}"),
                Locale::ZhCn => format!("按键 {code}"),
                Locale::Tr => format!("Tuş {code}"),
            }
        }
    };
    s.to_string()
}

pub fn describe(code: [u8; 4]) -> String {
    use crate::i18n::{locale, pick, Locale};
    if let Some((name, _)) = [Kind::Mouse, Kind::Wheel, Kind::Dpi, Kind::Media]
        .into_iter()
        .flat_map(items)
        .find(|(_, c)| *c == code)
    {
        return name.to_string();
    }
    match KeyAction::from_bytes(code) {
        KeyAction::Disabled => pick("Disabled", "禁用", "Devre dışı").to_string(),
        KeyAction::Key {
            modifier,
            key,
            key2,
        } => [modifier, key, key2]
            .iter()
            .filter(|&&k| k != 0)
            .map(|&k| hid_name(k))
            .collect::<Vec<_>>()
            .join(" + "),
        KeyAction::Consumer(c) => match locale() {
            Locale::En => format!("Media (0x{c:X})"),
            Locale::ZhCn => format!("多媒体 (0x{c:X})"),
            Locale::Tr => format!("Medya (0x{c:X})"),
        },
        _ => {
            let hex = code_to_hex(code);
            match locale() {
                Locale::En => format!("Unknown code {hex}"),
                Locale::ZhCn => format!("未知键值 {hex}"),
                Locale::Tr => format!("Bilinmeyen kod {hex}"),
            }
        }
    }
}

/// Slint klavye olayının metninden HID klavye kullanım kodu (ABD düzeni konumlarına göre).
/// Tek karakter beklenir: harf, rakam, işaret, Türkçe harfler ve Slint'in özel tuş karakterleri
/// (`Key.*`). Yalnızca değiştirici tuşlar (Shift, Ctrl, Alt...) ve tanınmayanlar `None`.
pub fn hid_from_slint(text: &str) -> Option<u8> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let code = match c {
        'a'..='z' => 4 + (c as u8 - b'a'),
        'A'..='Z' => 4 + (c as u8 - b'A'),
        '1'..='9' => 30 + (c as u8 - b'1'),
        '0' => 39,
        '!' | '@' | '#' | '$' | '%' | '^' | '&' | '*' | '(' | ')' => {
            30 + "!@#$%^&*()".find(c).map_or(0, |i| i as u8)
        }
        ' ' => 44,
        '-' | '_' => 45,
        '=' | '+' => 46,
        '[' | '{' => 47,
        ']' | '}' => 48,
        '\\' | '|' => 49,
        ';' | ':' => 51,
        '\'' | '"' => 52,
        '`' | '~' => 53,
        ',' | '<' => 54,
        '.' | '>' => 55,
        '/' | '?' => 56,
        // Türkçe Q düzeninde ABD konumları.
        'ğ' | 'Ğ' => 47,
        'ü' | 'Ü' => 48,
        'ş' | 'Ş' => 51,
        'İ' => 52,
        'ı' => 12,
        'ö' | 'Ö' => 54,
        'ç' | 'Ç' => 55,
        // Slint özel tuşları (i-slint-common key_codes).
        '\u{8}' => 42,                                              // Backspace
        '\u{9}' | '\u{19}' => 43,                                   // Tab, Backtab
        '\n' | '\r' => 40,                                          // Return
        '\u{1b}' => 41,                                             // Escape
        '\u{7f}' => 76,                                             // Delete
        '\u{14}' => 57,                                             // CapsLock
        '\u{F700}' => 82,                                           // yukarı ok
        '\u{F701}' => 81,                                           // aşağı ok
        '\u{F702}' => 80,                                           // sol ok
        '\u{F703}' => 79,                                           // sağ ok
        '\u{F704}'..='\u{F70F}' => 58 + (c as u32 - 0xF704) as u8,  // F1-F12
        '\u{F710}'..='\u{F71B}' => 104 + (c as u32 - 0xF710) as u8, // F13-F24
        '\u{F727}' => 73,                                           // Insert
        '\u{F729}' => 74,                                           // Home
        '\u{F72B}' => 77,                                           // End
        '\u{F72C}' => 75,                                           // Page Up
        '\u{F72D}' => 78,                                           // Page Down
        '\u{F72F}' => 71,                                           // Scroll Lock
        '\u{F730}' => 72,                                           // Pause
        '\u{F731}' => 70,                                           // SysReq / Print Screen
        // Ctrl+harf: bazı sistemler 1..=26 denetim karakteri gönderir.
        '\u{1}'..='\u{7}' | '\u{b}' | '\u{c}' | '\u{e}' | '\u{f}' | '\u{1a}' => 4 + (c as u8 - 1),
        _ => return None,
    };
    Some(code)
}

/// Türkçe Q düzeninde "i" harfi ABD'deki "'" konumundadır (HID 52); öteki harfler
/// `hid_from_slint` ile aynıdır.
pub fn hid_from_slint_for_layout(text: &str, turkish: bool) -> Option<u8> {
    if turkish && text == "i" {
        return Some(52);
    }
    hid_from_slint(text)
}

/// En az bir girişte sol tık var mı?
pub fn has_left_click(keys: &[[u8; 4]]) -> bool {
    keys.contains(&LEFT_CLICK)
}

/// Atama doğrulaması (config ve cihaz ile aynı kurallar): en az bir girişte sol tık olmalı ve her
/// giriş desteklenen bir tür olmalı.
pub fn validate(keys: &[[u8; 4]; USER_KEYS]) -> Result<(), String> {
    if !has_left_click(keys) {
        return Err(crate::i18n::pick(
            "At least one button must stay Left Click",
            "至少需保留一个按键为“左键点击”",
            "En az bir tuş sol tık olarak kalmalı",
        )
        .to_string());
    }
    if let Some(bad) = keys.iter().find(|c| !is_supported(**c)) {
        let hex = code_to_hex(*bad);
        return Err(match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Unsupported button code ({hex})"),
            crate::i18n::Locale::ZhCn => format!("不支持的按键键值（{hex}）"),
            crate::i18n::Locale::Tr => format!("Desteklenmeyen tuş kodu ({hex})"),
        });
    }
    Ok(())
}

/// `Profile.keys` metinlerini kodlara çevirir; 6 giriş değilse ya da biçim bozuksa `None`.
pub fn parse_codes(keys: &[String]) -> Option<[[u8; 4]; USER_KEYS]> {
    if keys.len() != USER_KEYS {
        return None;
    }
    let mut out = [[0u8; 4]; USER_KEYS];
    for (o, k) in out.iter_mut().zip(keys) {
        *o = parse_code_hex(k)?;
    }
    Some(out)
}

/// Kodları `Profile.keys` biçimine (büyük harf hex) çevirir.
pub fn to_hex(codes: &[[u8; 4]; USER_KEYS]) -> Vec<String> {
    codes.iter().map(|c| code_to_hex(*c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 5] = [
        Kind::Mouse,
        Kind::Wheel,
        Kind::Dpi,
        Kind::Media,
        Kind::Disabled,
    ];

    #[test]
    fn every_menu_action_roundtrips_and_is_supported() {
        for kind in KINDS {
            let n = sub_labels(kind).len().max(1);
            for sub in 0..n as i32 {
                let code = code_for(kind, sub).unwrap();
                assert!(is_supported(code), "{kind:?}/{sub}: {code:?}");
                assert_eq!(KeyAction::from_bytes(code).to_bytes(), code);
                assert_eq!(kind_of(code), kind, "{kind:?}/{sub}");
                assert_eq!(sub_index(code), sub, "{kind:?}/{sub}");
                // Menü girişinin adı kodundan geri bulunur ve boş değildir.
                assert!(!describe(code).is_empty());
            }
        }
        // Tür listesi sırası Kind::index ile aynı; menüde olmayan türlerde kod üretilmez.
        assert_eq!(KIND_LABELS.len(), 6);
        assert_eq!(code_for(Kind::Keyboard, 0), None);
        assert_eq!(code_for(Kind::Other, 0), None);
        assert_eq!(code_for(Kind::Mouse, 5), None);
        assert_eq!(code_for(Kind::Mouse, -1), None);
        for i in 0..=6 {
            assert_eq!(Kind::from_index(i).unwrap().index(), i);
        }
        assert_eq!(Kind::from_index(7), None);
        // Klavye kodları gidiş-dönüşte klavye kalır; menüdeki Win kısayolları klavye sayılmaz.
        let ctrl_c = key_code(224, 6, 0);
        assert!(is_supported(ctrl_c));
        assert_eq!(kind_of(ctrl_c), Kind::Keyboard);
        assert_eq!(kind_of([0, 0, 227, 15]), Kind::Media);
        assert_eq!(kind_of([0, 227, 8, 0]), Kind::Keyboard);
        assert_eq!(key_fields(ctrl_c), (224, 6, 0));
        assert_eq!(modifier_index(226), 3);
        // Menüde olmayan tüketici kodu ve tanınmayan kod "Diğer".
        assert_eq!(kind_of([3, 0x30, 0, 0]), Kind::Other);
        assert_eq!(kind_of([9, 1, 0, 0]), Kind::Other);
        // Varsayılan matris menüdeki girişlerle birebir eşleşir.
        let kinds: Vec<Kind> = DEFAULT_MATRIX.iter().map(|c| kind_of(*c)).collect();
        assert_eq!(
            kinds,
            [
                Kind::Mouse,
                Kind::Mouse,
                Kind::Mouse,
                Kind::Mouse,
                Kind::Mouse,
                Kind::Dpi
            ]
        );
        assert_eq!(validate(&DEFAULT_MATRIX), Ok(()));
        assert_eq!(parse_codes(&to_hex(&DEFAULT_MATRIX)), Some(DEFAULT_MATRIX));
    }

    #[test]
    fn describe_names() {
        assert_eq!(describe(key_code(224, 6, 0)), "Ctrl + C");
        assert_eq!(describe(key_code(0, 4, 5)), "A + B");
        assert_eq!(describe(key_code(227, 8, 0)), "Win + E");
        assert_eq!(describe([3, 233, 0, 0]), "Ses artır");
        assert_eq!(describe([1, 0, 0xF0, 0]), "Sol tık");
        assert_eq!(describe([1, 0, 0xF3, 0]), "Geri");
        assert_eq!(describe([20, 0, 4, 0]), "Geçici DPI");
        assert_eq!(describe([0, 0, 227, 15]), "Ekranı kilitle (Win+L)");
        assert_eq!(describe([0; 4]), "Devre dışı");
        assert_eq!(describe([0, 0, 58, 0]), "F1");
        assert_eq!(describe([0, 225, 100, 0]), "Shift + Tuş 100");
        assert_eq!(describe([3, 0x30, 0, 0]), "Medya (0x30)");
        assert_eq!(describe([9, 1, 0, 0]), "Bilinmeyen kod 09 01 00 00");
        assert_eq!(hid_name(104), "F13");
        assert_eq!(hid_name(115), "F24");
        assert_eq!(hid_name(89), "Num 1");
        assert_eq!(hid_name(98), "Num 0");
        assert_eq!(hid_name(79), "Sağ ok");
    }

    #[test]
    fn hid_from_slint_letters_digits_and_specials() {
        assert_eq!(hid_from_slint("a"), Some(4));
        assert_eq!(hid_from_slint("A"), Some(4));
        assert_eq!(hid_from_slint("z"), Some(29));
        assert_eq!(hid_from_slint("1"), Some(30));
        assert_eq!(hid_from_slint("9"), Some(38));
        assert_eq!(hid_from_slint("0"), Some(39));
        assert_eq!(hid_from_slint("!"), Some(30));
        assert_eq!(hid_from_slint(")"), Some(39));
        assert_eq!(hid_from_slint(" "), Some(44));
        assert_eq!(hid_from_slint("/"), Some(56));
        assert_eq!(hid_from_slint("ş"), Some(51));
        // Slint özel tuşları.
        assert_eq!(hid_from_slint("\n"), Some(40));
        assert_eq!(hid_from_slint("\u{1b}"), Some(41));
        assert_eq!(hid_from_slint("\u{8}"), Some(42));
        assert_eq!(hid_from_slint("\t"), Some(43));
        assert_eq!(hid_from_slint("\u{7f}"), Some(76));
        assert_eq!(hid_from_slint("\u{F700}"), Some(82));
        assert_eq!(hid_from_slint("\u{F703}"), Some(79));
        assert_eq!(hid_from_slint("\u{F704}"), Some(58));
        assert_eq!(hid_from_slint("\u{F70F}"), Some(69));
        assert_eq!(hid_from_slint("\u{F710}"), Some(104));
        assert_eq!(hid_from_slint("\u{F71B}"), Some(115));
        assert_eq!(hid_from_slint("\u{F729}"), Some(74));
        assert_eq!(hid_from_slint("\u{F72D}"), Some(78));
        // Ctrl+C denetim karakteri; değiştirici tuşlar tek başına, boş ve çok karakterli metin yok.
        assert_eq!(hid_from_slint("\u{3}"), Some(6));
        assert_eq!(hid_from_slint("\u{10}"), None);
        assert_eq!(hid_from_slint("\u{11}"), None);
        assert_eq!(hid_from_slint("\u{17}"), None);
        assert_eq!(hid_from_slint(""), None);
        assert_eq!(hid_from_slint("ab"), None);
        // Türkçe düzende "i" farklı konumdadır.
        assert_eq!(hid_from_slint_for_layout("i", false), Some(12));
        assert_eq!(hid_from_slint_for_layout("i", true), Some(52));
        assert_eq!(hid_from_slint_for_layout("ı", true), Some(12));
        // Her HID kodunun adı, çevrilen karakterin tuş adıyla çelişmez (A-Z, 0-9).
        for (c, n) in [("c", "C"), ("7", "7"), ("0", "0")] {
            assert_eq!(hid_name(hid_from_slint(c).unwrap()), n);
        }
    }

    #[test]
    fn validate_requires_left_click() {
        let mut keys = DEFAULT_MATRIX;
        assert_eq!(validate(&keys), Ok(()));
        // Sol tık başka girişe taşınabilir.
        keys[0] = [1, 0, 0xF1, 0];
        keys[5] = LEFT_CLICK;
        assert_eq!(validate(&keys), Ok(()));
        // Hiçbir girişte sol tık yoksa reddedilir.
        keys[5] = [0; 4];
        assert_eq!(
            validate(&keys),
            Err("En az bir tuş sol tık olarak kalmalı".to_string())
        );
        assert!(!has_left_click(&keys));
        // Desteklenmeyen kod (makro) reddedilir.
        let mut keys = DEFAULT_MATRIX;
        keys[3] = [9, 1, 2, 3];
        assert!(validate(&keys).unwrap_err().contains("09 01 02 03"));
    }

    #[test]
    fn pending_keyboard_kind_rules() {
        // Tuşsuz "Klavye" seçimi devre dışı koddur ama Klavye görünür.
        assert_eq!(display_kind([0; 4], true), Kind::Keyboard);
        assert_eq!(display_kind([0; 4], false), Kind::Disabled);
        // Kod doluysa gerçek koda göre tür görünür.
        assert_eq!(display_kind(LEFT_CLICK, true), Kind::Mouse);
        // Değiştirici "Yok"a dönünce kod [0;4] olur: satır bekleyen Klavye olarak kalmalı.
        assert_eq!(key_code(0, 0, 0), [0; 4]);
    }

    #[test]
    fn row_titles_match_glossary() {
        assert_eq!(ROW_TITLES[2], "Orta tuş");
        assert_eq!(ROW_HINTS[2], "tekerlek tıkı");
        assert!(ROW_HINTS
            .iter()
            .enumerate()
            .all(|(i, h)| i == 2 || h.is_empty()));
    }
}
