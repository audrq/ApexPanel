# v0.3 Arayüz yenileme ve kurulum sihirbazı — Uygulama planı

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ayar penceresini sol menülü tek yerleşim sistemine taşımak (7 sayfa, 3 adımlı Ekran akışı, Gelişmiş penceresi) ve tek MessageBox'lık kurulumu aynı exe içinde Slint kurulum/kaldırma sihirbazıyla değiştirmek; sürüm 0.3.0.

**Architecture:** Slint katmanı baştan yazılır, Rust sayfa mantığı (`model.rs`, `bridge.rs`, `client.rs`, `*_page.rs`) ve boru protokolü korunur. Önce belirteçler + ortak bileşenler (`ui/kit.slint`), sonra yeni iskelet eski sayfaları barındırır, sonra sayfalar tek tek değişir; saf mantık (etiketler, DPI ölçeği, durum türetme, seçim kuralları, güncelleme algılama) Slint'siz `src/ui/view.rs` ve `src/install.rs` içinde birim testli fonksiyonlara çıkarılır. Sihirbaz ayrı giriş bileşenidir (`ui/setup.slint`), yalnız `--kur`/`--kaldir` sürecinde örneklenir.

**Tech Stack:** Rust (stable), Slint 1.19 (fluent stili, `renderer-software`, `backend-winit`), windows-sys 0.61, serde/serde_json/toml.

**Spec:** [docs/specs/2026-12-20-arayuz-yeniden-design.md](../specs/2026-12-20-arayuz-yeniden-design.md) · Görsel referans: [docs/specs/2026-12-20-arayuz-maket.html](../specs/2026-12-20-arayuz-maket.html) (tarayıcıda açılır; üstteki anahtarlar: Ayar penceresi / Kurulum / Kaldırma, Açık / Koyu, 960 / 800 / 540)

Tüm yollar aksi yazılmadıkça `crates/apexpanel/` altındadır. Komutlar depo kökünden (`D:\Projeler\ApexPanel`) çalışır.

## Global Constraints

- Kaynak önceliği (§11.1): ölçü, renk, yerleşimde **maket**; davranış ve metinde **tasarım belgesi** kazanır.
- Slint 1.19 yazılım çizici: gölge, bulanıklık, degrade, **kesik/noktalı kenarlık yok**; kısmi kenarlıklı dönen halka yok; yuvarlak kap içinde `clip` ile kırpma yok (ilerleme dolgusunun kendi `border-radius`'u olur; küçük resimler keskin köşeli).
- Yalnız sistem fontları: "Segoe UI Variable Text" / "Segoe UI Variable Display", yoksa "Segoe UI"; simgeler "Segoe Fluent Icons", yoksa "Segoe MDL2 Assets".
- Pencere tercih 960×640, en küçük **800×540**; kenar çubuğu **200 px** sabit; içerik sol/sağ 24, üst 20; sayfa en çok **760 px**, sola yaslı; altta **32 px durum satırı**; üst bant öğeleri 40 px.
- Boşluk ölçeği yalnız `4 · 8 · 12 · 16 · 24 · 32`.
- Yazı ölçeği: sayfa başlığı 22/28 600 Display · büyük sayı 32/36 600 Display · kart başlığı 15/20 600 Display · gövde 13/18 400 · gövde vurgulu 13/18 600 · yardımcı 12/16 400 `muted`. En küçük yazı 12 px.
- Bileşen ölçüleri: kart köşe 8, 1 px `line`, iç yan 16, başlık satırı 48; ayar satırı min 52, dikey iç 10, üstte 1 px `line`, denetim sağa hizalı ve asla etiketin altına inmez; düğme/seçici/sayı girişi 32; büyük birincil 40 (yalnız "Standa gönder", "Kur"); anahtar 40×22; kaydırıcı çubuk 4, topuz 16; segmentli 30; köşe: denetim 6, kart 8, hap/rozet 11, profil çipi 18. Bir görünümde en çok bir birincil düğme.
- **Arka plan hizmetinin RAM'i artmaz** (boşta ~1,3–1,7 MB özel çalışma kümesi). Arka plan süreci hiçbir Slint penceresi örneklemez; `device/`, `apex-hid`, yazma güvenliği katmanları (yasak liste, sürücü denetimi, yedek, geri okuma) **değişmez**.
- Pencere < 50 MB özel çalışma kümesi; sihirbaz penceresi ayar penceresinden küçük.
- `ipc.rs` yalnız geriye uyumlu genişler (`#[serde(default)]`); eski hub ile yeni pencere, yeni hub ile eski pencere çalışır.
- 600 ms otomatik uygulama korunur; stand ekranına yazma yalnız açık "Standa gönder" düğmesiyle.
- Her görev sonunda uygulama derlenir ve çalışır; henüz yenilenmemiş eski sayfa yeni iskeletin içinde durur (§11.7).
- Arayüz metinleri Türkçe ve belgedeki gibi; kod tanımlayıcıları İngilizce, yorumlar mevcut kod gibi Türkçe.
- Her görevin doğrulaması: `cargo test -p apexpanel`, `cargo clippy -p apexpanel --all-targets -- -D warnings`, `cargo build -p apexpanel` temiz.
- Commit iletileri şu satırla biter: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`

## Review Focus

1. **Arka plan hizmeti çalışmıyor** (`ClientError::NoServer`): pencere açılır, kenar çubuğu "Bağlı değil · Arka plan hizmeti çalışmıyor", Genel bakış kartları "—", Uygulama'da "Başlat" etkin; hiçbir yerde panik yok. → Görev 2 `conn_view_without_server`.
2. **Eski hub (v0.2.5) `via_receiver` alanını göndermez**: durum çözülür, bağlantı türü "—", stand durumu `connected`'a düşer. → Görev 2 `status_without_via_receiver_is_compatible`, `conn_view_old_hub_falls_back`.
3. **Cihazdan 50'nin katı olmayan ya da aralık dışı DPI** (ör. 1234, 0, 60000): kaydırıcı konumu sınırlarda kalır, sayı kutusu kesin değeri gösterir, kaydırıcıdan dönen değer 50'nin katı ve 50–42000 içinde. → Görev 4 `dpi_slider_clamps_and_rounds`.
4. **`config.toml` farklı biçimlerde** (yok, CRLF, `autostart` satırı yok, `autostart=true` boşluksuz, başka anahtarda `false`): kurulumdaki açılışta başlatma seçimi doğru yazılır, başka satıra dokunulmaz. → Görev 11 `autostart_text_variants`.
5. **Farede etkin profil listenin 5. sırasından sonra ya da config'te yok** (silinmiş/yeniden adlandırılmış): Genel bakış listesi etkin profili yine gösterir, olmayan adı göstermez; şerit yanlış profili söylemez. → Görev 3 `overview_profiles_keeps_active_visible`, Görev 4 `profile_strip_rules`.

---

## Dosya yapısı

| Dosya | Sorumluluk | Görev |
|---|---|---|
| `ui/theme.slint` | Renk/yazı belirteçleri (`Theme`) | 1 |
| `ui/widgets.slint` | Temel denetimler (Button, Toggle, Slider, SpinBox, ComboBox, Segmented, TextField, ProgressBar, Icon…); eski düzen bileşenleri Görev 10'da silinir | 1, 10 |
| `ui/kit.slint` (yeni) | Yeni düzen bileşenleri: Card, SettingRow, PageHeader, PageBody, Banner, Pill, Chip, RadioDot, StepHeader, ClickCard, DialogOverlay, LoadingNote, NavItem, ProfileStrip | 1, 4 |
| `ui/state.slint` (yeni) | `ShellState` global: sayfa, bağlantı, üst bant, durum satırı | 2 |
| `ui/app.slint` | `AppWindow`: kenar çubuğu, üst bant, sayfa yeri, durum satırı, dışa aktarımlar | 2–10, 12 |
| `ui/pages/overview.slint` (yeni) | Genel bakış + `OverviewState` | 3 |
| `ui/pages/{mouse,keys,profiles,screen,battery,about}.slint` | Sayfalar baştan; `*State` global'leri dosyanın başında kalır, yalnız eklenir | 4–10 |
| `ui/setup.slint` (yeni) | `SetupWindow` + `SetupState` sihirbaz | 12 |
| `src/ui/view.rs` (yeni) | Slint'siz görünüm mantığı (durum, bant, durum satırı, DPI ölçeği, şerit, Genel bakış, Ekran adımları/gönder satırı, hizalama) | 2–8 |
| `src/ui/devopts.rs` (yeni) | Yalnız debug: `--sayfa=`, `--boyut=`, `--tema=` | 2 |
| `src/ui/overview_page.rs` (yeni) | Genel bakış bağlantıları | 3 |
| `src/ui/mod.rs`, `src/ui/*_page.rs`, `src/ui/model.rs`, `src/ui/keys.rs` | Mevcut mantık; bağlamalar yeni global'lere | 2–10 |
| `src/ipc.rs`, `src/hub.rs` | `StatusData.via_receiver` (geriye uyumlu) | 2 |
| `src/install.rs` | Kurulum/kaldırma adımları, seçenekler, algılama, argüman ayrıştırma | 11, 12 |
| `src/setup.rs` (yeni) | Sihirbaz penceresini sürer, adımları iş parçacığında çalıştırır | 12 |
| `assets/logo-128.png` (yeni), `tools/logo/logo.py` | Sihirbaz logosu | 12 |
| `tools/ekran/yakala.ps1` (yeni) | Pencere ekran görüntüsü (görsel karşılaştırma) | 2 |

## Görsel doğrulama yöntemi (Görev 2'den itibaren her görevde)

1. `cargo build -p apexpanel`
2. Hub: ayrı terminalde `target\debug\apexpanel.exe` (argümansız). Kullanıcının kurulu ApexPanel'i tepside çalışıyorsa ikinci hub açılmaz (tek örnek kilidi) ve pencere o hub'a bağlanır; bu durumda `via_receiver` gelmez, bağlantı türü "—" görünür — beklenen davranıştır. Kurulu sürümün ayar penceresi açıksa önce kapatılır (aksi halde `--ui` onu öne getirip çıkar). "Bağlı değil" görünümü için hub çalıştırılmadan açılır.
3. Pencere: `target\debug\apexpanel.exe --ui --sayfa=<0–6> --boyut=960x640 --tema=acik` (ayrıca `800x540`, `--tema=koyu`).
4. Yakalama: `powershell -NoProfile -File tools\ekran\yakala.ps1 -Baslik ApexPanel -Cikti <scratchpad>\<sayfa>-<boyut>-<tema>.png`
5. Maket: `docs/specs/2026-12-20-arayuz-maket.html` tarayıcıda; aynı sayfa/boyut/tema seçilip görüntü alınır. İki görüntü yan yana karşılaştırılır (ana oturum ya da Gemini Neon görsel incelemesi): kart/satır yükseklikleri, boşluklar, renkler, hizalama, 800×540'ta taşma/kesilme. Belirgin fark düzeltilir; kalan bilinçli farklar görev raporunda yazılır.

---

### Görev 1: Belirteçler ve ortak bileşen kütüphanesi

**Files:**
- Modify: `ui/theme.slint`, `ui/widgets.slint`, `src/ui/mod.rs`
- Create: `ui/kit.slint`
- Test: `src/ui/mod.rs` (tests modülü)

**Interfaces:**
- Consumes: —
- Produces:
  - `Theme` (global, `ui/theme.slint`): mevcut `bg, strip, surface, field, line, fg, muted, accent, on-accent, selected, hover, danger, ok, radius, icon-font` korunur (değerler §3.4'e güncellenir; `strip` = `side` değerinin takma adı olarak kalır, Görev 10'da silinir). Yeni `out` renkler: `side, line2, danger-bg, ok-bg, warn, warn-bg, track`. Yeni `in property <string> font-text: "Segoe UI Variable Text"`, `in property <string> font-display: "Segoe UI Variable Display"`, `in property <int> force-scheme: 0` (0 sistem, 1 açık, 2 koyu; `dark` = `force-scheme == 2 || (force-scheme == 0 && Palette.color-scheme == dark)`).
  - `widgets.slint`: `Button` yeni `in property <bool> danger: false` (kenar/yazı `danger`; `primary && danger` → dolgu `danger`); yükseklikler §3.5'e (32; `large` 40). `Toggle` 40×22 ve `label` boşken yalnız anahtar. `Slider` çubuk 4/topuz 16. `Segmented` 30. `ProgressBar` yeni `in property <length> bar-height: 8px`, `in property <color> fill: Theme.accent`; dolgunun kendi `border-radius`'u. Diğer imzalar aynı.
  - `kit.slint` (hepsi `export`):
    - `Card { in property <string> title; in property <string> note; in property <length> inner: 16px; @children }` — `title` boşsa başlık satırı yok; `note` başlığın sağında yardımcı yazı.
    - `SettingRow { in property <string> label; in property <string> help; in property <bool> enabled: true; in property <bool> top-line: true; @children }` — çocuklar sağdaki denetim alanı.
    - `PageHeader { in property <string> title; in property <string> subtitle; @children }` — çocuklar sağ eylem alanı; min 56, altı 16.
    - `PageBody { in property <bool> scroll: true; @children }` — sol 24, sağ 24, en çok 760 genişlik, kartlar arası 12.
    - `Banner { in property <int> kind; in property <string> text; @children }` — kind 0 bilgi (`selected`), 1 uyarı (`warn-bg`), 2 hata (`danger-bg`); 40 px; çocuklar sağdaki düğmeler.
    - `Pill { in property <string> text; in property <int> tone; in property <bool> dot: true; }` — tone 0 nötr/`muted`, 1 `ok`, 2 `warn`, 3 `danger`; 22 px, köşe 11.
    - `Chip { in property <string> text; in property <bool> added; in property <bool> selected; in property <bool> removable; in property <bool> live-dot; in property <bool> enabled: true; callback clicked(); callback removed(); }` — 36 px, köşe 18; `selected` dolgulu `accent` (Ekran) ya da `selected`+1 px `accent` kenar (Profiller: `added` kullanılmaz); `removable` ise sağda ✕ (`removed`).
    - `RadioDot { in property <bool> checked; in property <bool> enabled: true; callback clicked(); }` — 18 px.
    - `StepHeader { in property <int> number; in property <int> state; in property <string> title; in property <string> tag; }` — 26 px daire; state 0 normal, 1 vurgulu (`accent` kenar), 2 bitti (yeşil ✓), 3 soluk.
    - `ClickCard { in property <string> icon; in property <string> title; in property <string> help; in property <bool> enabled: true; callback clicked(); }` — 64 px, 1 px düz `line`, `bg` dolgu, üzerine gelince `selected`; Enter/Boşluk ile tıklanır.
    - `DialogOverlay { in property <string> title; in property <length> card-width: 420px; @children }` — `#000000a0` örtü, kart iç 20, başlık 17 px; çocuklar gövde + sağa dizili düğmeler.
    - `LoadingNote` — metin "Ayarlar henüz yüklenmedi. Arka plan çalışıyorsa birkaç saniye içinde yüklenir."
    - `NavItem { in property <string> icon; in property <string> text; in property <bool> selected; callback clicked(); }` — seçili: `selected` dolgu, 600, solda 3 px `accent` çubuk.
  - `src/ui/mod.rs`: `fn font_families(fonts_dir: &std::path::Path) -> (&'static str, &'static str, &'static str)` → (text, display, icon); `simge_yazi_tipi` bunu kullanıp `Theme` üç özelliğini yazar.

- [ ] **Adım 1: Başarısız testi yaz** (`src/ui/mod.rs` tests)

```rust
#[test]
fn font_families_fall_back_when_files_missing() {
    let dir = std::env::temp_dir().join(format!("apx-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(font_families(&dir), ("Segoe UI", "Segoe UI", "Segoe MDL2 Assets"));
    std::fs::write(dir.join("SegUIVar.ttf"), b"").unwrap();
    std::fs::write(dir.join("SegoeIcons.ttf"), b"").unwrap();
    assert_eq!(
        font_families(&dir),
        ("Segoe UI Variable Text", "Segoe UI Variable Display", "Segoe Fluent Icons")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
```

- [ ] **Adım 2:** `cargo test -p apexpanel font_families` → FAIL (`font_families` yok).
- [ ] **Adım 3:** `font_families` yaz; `simge_yazi_tipi(&AppWindow)` `%WINDIR%\Fonts` ile çağırıp `Theme.font-text/font-display/icon-font`'u yazar. `AppWindow.default-font-family: Theme.font-text`.
- [ ] **Adım 4:** `theme.slint` değerlerini §3.4 tablosundan birebir yaz (açık/koyu). `widgets.slint` ölçülerini güncelle, `Button.danger` ekle. `kit.slint` bileşenlerini yukarıdaki imzalarla yaz; yalnız düz `Rectangle`/`Text`/`TouchArea`/`FocusScope`. Bileşenlerin görünüşü için maketteki karşılık gelen CSS sınıflarına bak.
- [ ] **Adım 5:** `cargo test -p apexpanel` PASS; `cargo clippy -p apexpanel --all-targets -- -D warnings` temiz; `cargo build -p apexpanel` (kit.slint henüz kullanılmıyorsa `app.slint` içinde `import { Card } from "kit.slint";` ile derlemeye dahil et — Slint kullanılmayan bileşeni de denetler). Eski sayfalar açılıp göz atılır: bozulma yok (renk tonu değişimi beklenir).
- [ ] **Adım 6: Commit**

```bash
git add crates/apexpanel/ui crates/apexpanel/src/ui/mod.rs
git commit -m "feat(arayüz): v0.3 belirteçleri ve ortak bileşen kütüphanesi" -m "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Görev 2: Yeni iskelet (kenar çubuğu, üst bant, durum satırı) — eski sayfaları barındırır

**Files:**
- Create: `ui/state.slint`, `src/ui/view.rs`, `src/ui/devopts.rs`, `tools/ekran/yakala.ps1`
- Modify: `ui/app.slint`, `src/ui/mod.rs`, `src/ui/model.rs` (`status_line` ve testleri silinir), `src/ui/screen_page.rs` (`PAGE`, sayfa okuma), `src/ui/about_page.rs`, `src/ipc.rs`, `src/hub.rs`

**Interfaces:**
- Consumes: Görev 1 `NavItem`, `Banner`, `Pill`, `PageHeader`, `PageBody`, `Theme.force-scheme`.
- Produces:
  - `ShellState` (global, `ui/state.slint`, `app.slint`'ten dışa aktarılır):
    ```slint
    export global ShellState {
        in-out property <int> page: 0;   // 0 Genel bakış, 1 Fare, 2 Tuşlar, 3 Profiller, 4 Ekran, 5 Bildirimler, 6 Uygulama
        in property <bool> connected;    // fare bağlı ve yazılabilir: canlı eylemler bununla etkin
        in property <bool> stand;        // alıcı/stand bağlı
        in property <bool> background-running;
        in property <string> conn-title; // kenar çubuğu kutusu 1. satır
        in property <string> conn-detail;// 2. satır
        in property <string> version;
        in property <string> active-profile;
        in property <bool> driver-conflict;
        in property <bool> driver-leftover;
        in property <string> banner-text;
        in property <int> banner-kind;   // 0 yok, 1 bilgi, 2 hata
        in property <bool> banner-retry;
        in property <string> status-text;
        in property <int> status-kind;   // 0 muted, 1 ok, 2 hata
        in property <bool> status-actions;
        callback retry-clicked();
        callback revert-clicked();
        callback banner-dismissed();
        callback kill-helper-clicked();
    }
    ```
  - `AppWindow`: kök özelliklerin tümü (status-text, connected, error-text, current-page, dirty, saving, auto-pending, apply-status, apply-error, driver-*, info-*) ve dört geri çağrı **kaldırılır**; Rust `win.global::<ShellState>()` kullanır. `title: "ApexPanel"`, `preferred-width: 960px; preferred-height: 640px; min-width: 800px; min-height: 540px`.
  - `src/ipc.rs`: `StatusData` yeni alan `#[serde(default)] pub via_receiver: Option<bool>` (alıcı/stand üzerinden bağlı; eski hub'da `None`).
  - `src/hub.rs::status_data`: `via_receiver: self.device.as_ref().map(|d| d.screen)`.
  - `src/ui/view.rs`:
    ```rust
    pub struct ConnView { pub connected: bool, pub stand: bool, pub title: String, pub detail: String,
                          pub link: String, pub battery: Option<u8>, pub overview_sub: String }
    pub fn conn_view(r: &Result<StatusData, ClientError>) -> ConnView;
    pub struct BannerView { pub text: String, pub kind: i32, pub retry: bool }
    pub fn banner_view(info: &str, info_error: bool, info_retry: bool,
                       hub_error: Option<&str>, dismissed_hub: Option<&str>) -> BannerView;
    #[derive(Debug, Clone, PartialEq)]
    pub enum Apply { Idle, Pending, Applied { hour: u8, minute: u8 }, Failed, Blocked(String) }
    pub struct StatusView { pub text: String, pub kind: i32, pub actions: bool }
    pub fn status_view(apply: &Apply, connected: bool) -> StatusView;
    ```
  - `src/ui/devopts.rs`: `pub struct DevOpts { pub page: Option<i32>, pub size: Option<(u32, u32)>, pub dark: Option<bool> }`, `pub fn parse(args: &[String]) -> DevOpts` (`--sayfa=N` 0–6, `--boyut=WxH`, `--tema=acik|koyu`; geçersiz değer yok sayılır). Yalnız `#[cfg(debug_assertions)]` altında uygulanır.
  - `Shell` (mod.rs): yeni alanlar `apply: RefCell<view::Apply>`, `banner: RefCell<(String, bool, bool)>` (metin, hata, yeniden dene), `hub_error: RefCell<Option<String>>`, `dismissed_hub: RefCell<Option<String>>`, `last_status: RefCell<Option<StatusData>>`. Yeni yöntemler: `pub fn info(&self, text: impl Into<String>, error: bool)` (imza aynı), `fn info_retry(&self, text: String)`, `fn show_banner(&self)`, `fn set_apply(&self, a: view::Apply)` (eski `set_status`'un yerine; `ShellState` durum alanlarını `status_view` ile yazar), `fn retry(self: &Rc<Self>)` (`seen` temizlenir, `auto_save` çağrılır). `screen_page::PAGE` = 4 ve `drop_file` sayfayı `ShellState.page`'den okur.

- [ ] **Adım 1: Başarısız testleri yaz** (`src/ui/view.rs` tests ve `src/ipc.rs` tests)

```rust
fn st(connected: bool, awake: bool, battery: Option<u8>, via: Option<bool>) -> StatusData {
    StatusData { connected, mouse_awake: awake, battery, via_receiver: via,
                 active_profile: "Ofis".into(), ..StatusData::default() }
}
#[test]
fn conn_view_without_server() {
    let v = conn_view(&Err(ClientError::NoServer));
    assert!(!v.connected && !v.stand);
    assert_eq!((v.title.as_str(), v.detail.as_str()), ("Bağlı değil", "Arka plan hizmeti çalışmıyor"));
    assert_eq!((v.link.as_str(), v.battery), ("—", None));
}
#[test]
fn conn_view_connected_via_receiver() {
    let v = conn_view(&Ok(st(true, true, Some(80), Some(true))));
    assert!(v.connected && v.stand);
    assert_eq!(v.title, "Bağlı");
    assert_eq!(v.detail, "AJ159 APEX · Pil %80");
    assert_eq!(v.link, "Kablosuz · 2.4G");
    assert_eq!(v.overview_sub, "AJ159 APEX bağlı ve hazır.");
}
#[test]
fn conn_view_wired_and_asleep_and_absent() {
    let w = conn_view(&Ok(st(true, true, None, Some(false))));
    assert_eq!((w.link.as_str(), w.stand, w.detail.as_str()), ("Kablolu", false, "AJ159 APEX"));
    let a = conn_view(&Ok(st(true, false, Some(50), Some(true))));
    assert_eq!((a.title.as_str(), a.connected), ("Fare uyuyor", true));
    let n = conn_view(&Ok(st(false, false, None, Some(false))));
    assert_eq!((n.title.as_str(), n.connected), ("Bağlı değil", false));
    assert_eq!(n.overview_sub, "Fare bulunamadı. Alıcının takılı olduğundan emin olun.");
}
#[test]
fn conn_view_driver_conflict() {
    let mut s = st(false, true, Some(80), Some(true));
    s.driver_conflict = true;
    let v = conn_view(&Ok(s));
    assert_eq!((v.title.as_str(), v.detail.as_str()), ("Yazma durduruldu", "Orijinal Ajazz programı açık"));
    assert!(!v.connected);
}
#[test]
fn conn_view_old_hub_falls_back() {
    let v = conn_view(&Ok(st(true, true, None, None)));
    assert_eq!((v.link.as_str(), v.stand), ("—", true));
}
#[test]
fn banner_prefers_info_then_undismissed_hub_error() {
    assert_eq!(banner_view("Kaydedilemedi: x", true, true, Some("e"), None).kind, 2);
    assert!(banner_view("Kaydedilemedi: x", true, true, None, None).retry);
    assert_eq!(banner_view("Yedek geri yüklendi", false, false, None, None).kind, 1);
    let hub = banner_view("", false, false, Some("Yazma doğrulanamadı"), None);
    assert_eq!((hub.text.as_str(), hub.kind, hub.retry), ("Yazma doğrulanamadı", 2, false));
    assert_eq!(banner_view("", false, false, Some("e"), Some("e")).kind, 0);
    assert_eq!(banner_view("", false, false, Some("e2"), Some("e")).kind, 2);
    assert_eq!(banner_view("", false, false, Some(""), None).kind, 0);
}
#[test]
fn status_view_texts() {
    assert_eq!(status_view(&Apply::Pending, true).text, "Uygulanıyor…");
    let ok = status_view(&Apply::Applied { hour: 14, minute: 2 }, true);
    assert_eq!((ok.text.as_str(), ok.kind, ok.actions), ("✓ Uygulandı · 14:02", 1, false));
    let f = status_view(&Apply::Failed, true);
    assert_eq!((f.text.as_str(), f.kind, f.actions), ("⚠ Uygulanamadı — ayrıntı üstte", 2, true));
    let b = status_view(&Apply::Blocked("Henüz profil yok".into()), true);
    assert_eq!((b.kind, b.actions), (2, true));
    let off = status_view(&Apply::Applied { hour: 1, minute: 1 }, false);
    assert_eq!(off.text, "Bağlı değil · değişiklikler kaydedilir, fare bağlanınca uygulanır");
    assert_eq!(status_view(&Apply::Idle, true).text, "");
    assert_eq!(status_view(&Apply::Pending, false).text, "Uygulanıyor…");
}
```

`src/ipc.rs`:
```rust
#[test]
fn status_without_via_receiver_is_compatible() {
    let old = r#"{"connected":true,"mouse_awake":true,"battery":null,"active_profile":"A","pinned":null,"driver_conflict":false,"dpi_stages":[],"active_stage":0,"config_broken":false}"#;
    assert_eq!(serde_json::from_str::<StatusData>(old).unwrap().via_receiver, None);
}
```

`src/ui/devopts.rs`:
```rust
#[test]
fn parses_dev_options() {
    let a = |v: &[&str]| parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let o = a(&["--ui", "--sayfa=4", "--boyut=800x540", "--tema=koyu"]);
    assert_eq!((o.page, o.size, o.dark), (Some(4), Some((800, 540)), Some(true)));
    let bad = a(&["--sayfa=9", "--boyut=800", "--tema=mor"]);
    assert_eq!((bad.page, bad.size, bad.dark), (None, None, None));
    assert_eq!(a(&["--tema=acik"]).dark, Some(false));
}
```

- [ ] **Adım 2:** `cargo test -p apexpanel` → FAIL (tanımsız `view`, `devopts`, `via_receiver`).
- [ ] **Adım 3:** `view.rs` + `devopts.rs` yaz; `ui/mod.rs`'e `mod view; mod devopts;`. Kurallar: `conn_view` — `Err(NoServer)` → detail "Arka plan hizmeti çalışmıyor", diğer `Err(e)` → detail `e.to_string()`; `driver_conflict` → yukarıdaki metin; `stand = via_receiver.unwrap_or(connected)` (yalnız `connected` iken), `link`: `Some(true)` "Kablosuz · 2.4G", `Some(false)` "Kablolu", `None` ya da bağlı değil "—"; detail bağlıyken "AJ159 APEX" + varsa " · Pil %N". `status_view` — bağlı değilken `Pending/Failed/Blocked` kendi metnini, `Idle/Applied` "Bağlı değil · …" metnini verir. `Blocked(why)` metni `why`.
- [ ] **Adım 4:** `ipc.rs` alanı, `hub.rs` doldurma. `model::status_line` ve testlerini sil.
- [ ] **Adım 5:** `ui/state.slint` + `app.slint` yeniden: solda 200 px kenar çubuğu (`Theme.side`, sağda 1 px `line`): üstte "ApexPanel", 7 `NavItem` (§2 simge kodları: E80F, E962, E765, E77B, E7F4, ayırıcı, E7ED, E713), altta bağlantı kutusu (nokta `ok`/gri + `conn-title`, `conn-detail`) ve "Sürüm " + `version`. Sağda dikey: üst bant (`driver-conflict` → `Banner kind:1`, metin §7 "Süreci kapat" satırı [leftover] ya da "Orijinal Ajazz programı çalışıyor — yazma durduruldu. Devam etmek için önce onu kapatın.", leftover'da "Süreci kapat" düğmesi; `banner-kind > 0` → `Banner` + `banner-retry` ise "Yeniden dene" + her zaman "Kapat"), sayfa yeri, 32 px durum satırı (sağa yaslı `status-text`, `status-kind` rengi; `status-actions` → düz "Yeniden dene" + "Geri al"). Sayfa yeri: 0 → geçici yer tutucu (`PageHeader { title: "Genel bakış"; subtitle: ShellState.conn-title; }`), 1 `MousePage`, 2 `KeysPage`, 3 `ProfilesPage`, 4 `ScreenPage { connected: ShellState.stand; }`, 5 `BatteryPage`, 6 `AboutPage`.
- [ ] **Adım 6:** `mod.rs` bağla: `handle_status` → `conn_view` ile `ShellState` yazar, `last_status` saklar, `hub_error` = `last_error`, değiştiyse `show_banner`; `info`/`info_retry` → `banner` + `show_banner`; `banner-dismissed` → info boşsa `dismissed_hub = hub_error`, info'yu temizler; `store` hata yolu `set_apply(Failed)` + `info_retry(text)`; başarı `set_apply(Applied{..})` (saat `crate::screen_store::local_now().0`'ın saat/dakika alanları); `auto_save` engelinde `set_apply(Blocked(why))`; `schedule_apply` bekleyişte `Pending`, iptalde `Idle`. `retry-clicked` → `retry()`, `revert-clicked` → mevcut revert gövdesi. `ShellState.version = env!("CARGO_PKG_VERSION")`. `about_page` arka plan durumunu `ShellState.background-running`'den de alır. `run()` içinde debug `devopts::parse` → `page`, `Theme.force-scheme`, `window().set_size(LogicalSize)`.
- [ ] **Adım 7:** `tools/ekran/yakala.ps1` (`param([string]$Baslik, [string]$Cikti)`): `FindWindow(null,$Baslik)` → `SetForegroundWindow` → 300 ms bekle → `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` dikdörtgeni → `System.Drawing.Graphics.CopyFromScreen` → PNG. Pencere yoksa çıkış kodu 1.
- [ ] **Adım 8:** `cargo test -p apexpanel` PASS, clippy temiz, build. Görsel doğrulama: sayfa 1 ve 4, 960×640 ve 800×540, açık/koyu; kenar çubuğu, üst bant (hub yokken "Bağlı değil" kutusu), durum satırı maketle karşılaştırılır. Eski sayfalar iskelette çalışır (Fare'de DPI değiştir → durum satırı "Uygulanıyor…" → "✓ Uygulandı · SS:DD").
- [ ] **Adım 9: Commit** — `git add crates/apexpanel tools/ekran` · ileti: `feat(arayüz): sol menülü yeni iskelet, üst bant ve durum satırı` + boş satır + Co-Authored-By satırı.

---

### Görev 3: Genel bakış sayfası

**Files:**
- Create: `ui/pages/overview.slint`, `src/ui/overview_page.rs`
- Modify: `ui/app.slint` (sayfa 0), `src/ui/mod.rs` (`refresh_all`, `handle_status`, `install`), `src/ui/view.rs`, `src/ui/profiles_page.rs` (`send_pin` ve uygulama fonksiyonu `pub(super)`)

**Interfaces:**
- Consumes: `ShellState` (Görev 2), `conn_view`/`ConnView`, `Shell.last_status`, `mouse_page::change_named(sh, name, f) -> bool` (mevcut), kit bileşenleri.
- Produces:
  - `ui/pages/overview.slint`:
    ```slint
    export struct OverviewProfile { name: string, is-default: bool, on-mouse: bool }
    export global OverviewState {
        in property <bool> ready;
        in property <string> battery-text;   // "%80" ya da "—"
        in property <float> battery-frac;    // 0..1
        in property <int> battery-level;     // 0 ok, 1 warn, 2 danger
        in property <string> link-text;      // ConnView.link
        in property <string> dpi-text;       // "1600 DPI" ya da "—"
        in property <[int]> stages;
        in property <int> active-stage;      // -1 bilinmiyor
        in property <[OverviewProfile]> profiles;  // en çok 5
        in property <int> profile-total;
        in property <bool> pinned;           // etkin profil sabitli mi
        in property <string> stand-line;     // "Bağlı" / "Bağlı değil"
        in property <string> background-line;// "Çalışıyor" / "Çalışmıyor"
        in property <bool> original-running;
        callback stage-clicked(int);
        callback profile-clicked(string);
        callback pin-toggled(bool);
    }
    export component OverviewPage inherits Rectangle { }
    ```
  - `view.rs`: `pub fn battery_level(pct: Option<u8>) -> i32`; `pub fn overview_profiles(names: &[String], active: &str, max: usize) -> Vec<usize>` (gösterilecek dizinler).
  - `profiles_page.rs`: `pub(super) fn send_pin(sh: &Rc<Shell>, name: Option<String>)`, `pub(super) fn apply_profile(sh: &Rc<Shell>, name: String)` (mevcut `apply-clicked` gövdesi; onu da bu çağırır).
  - `overview_page.rs`: `pub fn install(sh: &Rc<Shell>, win: &AppWindow)`, `pub fn refresh(win: &AppWindow, st: &model::EditState, status: Option<&StatusData>, conn: &view::ConnView)`.

- [ ] **Adım 1: Başarısız testler** (`view.rs`)

```rust
#[test]
fn battery_levels() {
    assert_eq!([None, Some(80), Some(21), Some(20), Some(11), Some(10), Some(0)].map(battery_level),
               [0, 0, 0, 1, 1, 2, 2]);
}
#[test]
fn overview_profiles_keeps_active_visible() {
    let n: Vec<String> = ["A", "B", "C", "D", "E", "F", "G"].map(String::from).to_vec();
    assert_eq!(overview_profiles(&n, "B", 5), vec![0, 1, 2, 3, 4]);
    assert_eq!(overview_profiles(&n, "G", 5), vec![0, 1, 2, 3, 6]);
    assert_eq!(overview_profiles(&n, "Yok", 5), vec![0, 1, 2, 3, 4]);
    assert_eq!(overview_profiles(&n[..2], "", 5), vec![0, 1]);
}
```

- [ ] **Adım 2:** `cargo test -p apexpanel overview` → FAIL.
- [ ] **Adım 3:** Fonksiyonları yaz. `refresh` kuralları: DPI düzeyleri farede etkin profilin config'teki `dpi_stages`'i, profil config'te yoksa `status.dpi_stages`; `active-stage` bağlıyken `status.active_stage`, değilse -1 ve `dpi-text` "—"; pil `conn.battery`; `pinned` = `cfg.pinned_profile == active`; `original-running` = `status.driver_conflict`.
- [ ] **Adım 4:** `overview.slint`: §4.1 düzeni (2×2 eşit kutu, aralık 12). Pil: başlık + sağda `link-text`, büyük sayı, 8 px `ProgressBar` (`fill` düzeye göre `ok/warn/danger`), altta "%20 ve %10'da uyarı verilir." + düz "Değiştir" (→ `ShellState.page = 5`). "şarj var" satırı yok (veri yok). Hassasiyet: `dpi-text` + 4 sütun düzey düğmeleri (48 px, "Düzey N" / değer; seçili `selected` + `accent` kenar), `enabled: ShellState.connected`. Profil: 32 px satırlar (`RadioDot` + ad + `Pill` "Varsayılan" / "● Şu an farede"), `enabled: ShellState.connected`; `profile-total > 5` ise "Tüm profiller (N) →" (→ page 3); altında `SettingRow { label: "Bu profile sabitle" }` + `Toggle`. Bağlantı: 4 satır (Fare: `ShellState.conn-title` + `link-text`; Stand ekranı: `stand-line` + düz "Ekranı değiştir →" (page 4); Arka plan: `background-line`; Orijinal Ajazz programı: "Kapalı" / kırmızı nokta "Çalışıyor"). Başlık alt satırı `conn.overview_sub`. `!ready` → `LoadingNote`.
- [ ] **Adım 5:** Bağla: `stage-clicked(i)` → etkin profil adıyla `change_named(.., |p| p.active_stage = i as u8)`; `profile-clicked(name)` → `apply_profile`; `pin-toggled(on)` → `send_pin(Some(active) | None)`. `refresh_all` ve `handle_status` `overview_page::refresh` çağırır. `app.slint` sayfa 0 → `OverviewPage`.
- [ ] **Adım 6:** Test/clippy/build; görsel doğrulama sayfa 0 (hub'lı ve hub'sız, 960 ve 800). Hub'lı denemede düzey düğmesine tıkla → OSD/durum satırı uygulanır.
- [ ] **Adım 7: Commit** — `feat(arayüz): Genel bakış sayfası` + Co-Authored-By.

---

### Görev 4: Fare sayfası (+ profil şeridi)

**Files:**
- Modify: `ui/pages/mouse.slint`, `src/ui/mouse_page.rs`, `src/ui/view.rs`, `ui/kit.slint` (`ProfileStrip`), `ui/state.slint`, `src/ui/mod.rs`

**Interfaces:**
- Consumes: `ShellState`, kit, `profiles_page::apply_profile` (Görev 3).
- Produces:
  - `view.rs`: `pub fn dpi_to_slider(dpi: u32) -> i32` (0..=1000), `pub fn slider_to_dpi(pos: i32) -> u32`, `pub fn profile_strip(selected: &str, active: &str) -> Option<String>`.
  - `ShellState` ekleri: `in property <string> strip-text;` (boş: gizli), `callback strip-activate();`.
  - `kit.slint`: `ProfileStrip { }` — `ShellState.strip-text` boş değilse 32 px `selected` zeminli şerit: metin + düz "Etkinleştir" (`enabled: ShellState.connected`, → `ShellState.strip-activate()`).
  - `mouse.slint`: `StageRow { dpi: int, pos: int }` (`dpi_f` kalkar; `pos` = `dpi_to_slider`); `MouseState` yeni `callback stage-slid(int, int)` (dizin, konum 0..1000). Diğer `MouseState` özellik/geri çağrıları aynı.
  - Etkinleştir → `apply_profile(sh, selected)`.

- [ ] **Adım 1: Başarısız testler** (`view.rs`)

```rust
#[test]
fn dpi_slider_piecewise() {
    assert_eq!([0, 250, 500, 750, 1000].map(slider_to_dpi), [50, 1650, 3200, 22600, 42000]);
    assert_eq!([50, 3200, 42000].map(dpi_to_slider), [0, 500, 1000]);
    for d in (50..=3200).step_by(50) { assert_eq!(slider_to_dpi(dpi_to_slider(d)), d); }
    for d in (3250..=42000).step_by(50) { assert!(slider_to_dpi(dpi_to_slider(d)).abs_diff(d) <= 50); }
    for p in 0..1000 { assert!(slider_to_dpi(p) <= slider_to_dpi(p + 1)); }
}
#[test]
fn dpi_slider_clamps_and_rounds() {
    assert_eq!((dpi_to_slider(0), dpi_to_slider(60000)), (0, 1000));
    assert_eq!((slider_to_dpi(-5), slider_to_dpi(2000)), (50, 42000));
    let p = dpi_to_slider(1234);
    assert!((0..=500).contains(&p));
    assert_eq!(slider_to_dpi(p) % 50, 0);
}
#[test]
fn profile_strip_rules() {
    assert_eq!(profile_strip("Ofis", "CS2").as_deref(), Some("Yalnız 'Ofis' profiline kaydedilir."));
    assert_eq!(profile_strip("Ofis", "Ofis"), None);
    assert_eq!(profile_strip("Ofis", ""), None);
    assert_eq!(profile_strip("", "CS2"), None);
}
```

- [ ] **Adım 2:** FAIL doğrula.
- [ ] **Adım 3:** Uygula. Ölçek: `pos ≤ 500` → `50 + pos·3150/500`, üstü → `3200 + (pos−500)·38800/500`; sonuç en yakın 50'ye (`(v+25)/50*50`), 50–42000'e kırpılır; ters yönde en yakın tamsayı konum, 0–1000'e kırpılır. Şerit `refresh_all` ve etkin profil değişiminde (`handle_status`) yazılır.
- [ ] **Adım 4:** `mouse.slint` §4.2: `PageHeader` (sağda "Düzenlenen profil" + 180 px `ComboBox`), `ProfileStrip`, `PageBody`. Kart "Hassasiyet (DPI)" (`note: "En fazla 8 düzey · işaretli olan şu an kullanılır"`): 44 px satır `RadioDot` · "Düzey N" (64) · `Slider` (0–1000, adım 1, `released` → `stage-slid`) · `SpinBox` 76 px (50–42000, adım 50 → `stage-changed`) · çöp `IconButton` 32 (`can-remove-stage`); etkin satır `selected` zemin; altta 40 px "+ Düzey ekle" (1 px düz `line`, `bg`; `can-add-stage` false iken gizli). Kart "Tepki": 5 `SettingRow`, etiket/yardımcı metinleri §7 sözlüğünden birebir: "Güncelleme hızı (Hz)" `Segmented` modeli `["125","250","500","1k","2k","4k","8k"]`; "Tıklama gecikmesi" `Slider` 2–10 + "N ms"; "Kaldırma yüksekliği" `["Düşük","Orta","Yüksek"]`; "Düz çizgi desteği" `Toggle`; "Boşta uyku süresi (2.4G)" `Toggle` (açılınca solunda `SpinBox` + "sn · 0 = hiç uyuma", kapalıyken yardımcı "Fare kendi değerini kullanır."; aç → `sleep-changed(sleep-s)`, kapat → `sleep-cleared()`). Sayfa sonu düz `Button` "Ayarları fareden yeniden oku" (`enabled: ShellState.connected && !reading`).
- [ ] **Adım 5:** `mouse_page.rs`: `refresh` `pos`'u yazar; `on_stage_slid(i, pos)` → `change(.., |p| model::set_stage(p, i, view::slider_to_dpi(pos)))`.
- [ ] **Adım 6:** Test/clippy/build; görsel doğrulama sayfa 1 (960, 800×540: 7 parçalı Hz seçici tek satırda sığar; sığmazsa yardımcı metin kısalır, denetim aynı kalır). Kaydırıcının ortası 3200'ü gösterir.
- [ ] **Adım 7: Commit** — `feat(arayüz): Fare sayfası ve profil şeridi` + Co-Authored-By.

---

### Görev 5: Tuşlar sayfası

**Files:**
- Modify: `ui/pages/keys.slint`, `src/ui/keys.rs`, `src/ui/keys_page.rs`

**Interfaces:**
- Consumes: `ProfileStrip`, kit, `ShellState.connected`.
- Produces: `keys.rs`: `ROW_TITLES = ["Sol tuş", "Sağ tuş", "Orta tuş", "İleri yan tuş", "Geri yan tuş", "DPI tuşu"]`, yeni `pub const ROW_HINTS: [&str; USER_KEYS] = ["", "", "tekerlek tıkı", "", "", ""]`. `KeyRow` yeni alan `hint: string`. `KeysState` diğer alanları aynı.

- [ ] **Adım 1: Başarısız test** (`keys.rs` tests)

```rust
#[test]
fn row_titles_match_glossary() {
    assert_eq!(ROW_TITLES[2], "Orta tuş");
    assert_eq!(ROW_HINTS[2], "tekerlek tıkı");
    assert!(ROW_HINTS.iter().enumerate().all(|(i, h)| i == 2 || h.is_empty()));
    assert_eq!(KIND_LABELS, ["Devre dışı", "Fare tuşu", "Tekerlek", "DPI", "Klavye", "Medya ve Windows"]);
}
```

- [ ] **Adım 2:** FAIL doğrula. **Adım 3:** Sabitleri değiştir, `keys_page::refresh` `hint`'i doldurur.
- [ ] **Adım 4:** `keys.slint` §4.3: başlık + profil seçici, `ProfileStrip`; Kart A tek `SettingRow` "Bu profilde tuşları değiştir" / "Kapalıyken farenin kendi tuş ayarlarına dokunulmaz." + `Toggle`; açıkken Kart B "Tuş atamaları" (`note` kilit simgeli "En az bir tuş Sol tık olarak kalmalı"), `warn-text` kartın üstünde `ErrorText`; sütun başlıkları "Tuş | İşlev | Seçenek", genişlik 130 / 140 / esner; 52 px satır: ad (600) + `hint` (12 muted) · işlev `ComboBox` · seçenek `ComboBox` ya da Klavye'de değiştirici (76) + "+" + yakalama kutusu. Yakalamada kutu vurgulanır ve yazısı "Tuşa basın… (Esc iptal)" olur; ayrı ipucu metni yok; "+ ikinci tuş" bağlantısı korunur. Sayfa sonu düz "Tuşları fareden yeniden oku" (`ShellState.connected`).
- [ ] **Adım 5:** Test/clippy/build; görsel doğrulama sayfa 2 (anahtar açık/kapalı, Klavye satırı, yakalama durumu).
- [ ] **Adım 6: Commit** — `feat(arayüz): Tuşlar sayfası` + Co-Authored-By.

---

### Görev 6: Profiller sayfası

**Files:**
- Modify: `ui/pages/profiles.slint`, `src/ui/profiles_page.rs`, `src/ui/view.rs`

**Interfaces:**
- Consumes: `Chip`, `DialogOverlay`, `Card`, `SettingRow`, `Pill`, `ShellState.connected`.
- Produces: `ProfilesState` mevcut alan/geri çağrılar aynı (dialog-mode değerleri `DIALOG_NEW/COPY/RENAME/DELETE` aynı). Yeni: `in property <bool> selected-on-mouse;`, `in property <string> default-hint;`. `view.rs`: `pub fn default_hint(default: &str) -> String`. `SAVE_FIRST` metni "Kaydedilmemiş değişiklik var: uygulanmasını bekleyin." olur.

- [ ] **Adım 1: Başarısız test**

```rust
#[test]
fn default_hint_names_profile() {
    assert_eq!(default_hint("Ofis"), "Şu an varsayılan profil: Ofis");
    assert_eq!(default_hint(""), "Şu an varsayılan profil: —");
}
```

- [ ] **Adım 2:** FAIL. **Adım 3:** Uygula; `refresh` `selected-on-mouse = active_profile == selected`, `default-hint` yazar.
- [ ] **Adım 4:** `profiles.slint` §4.4: başlık sağında birincil "+ Yeni profil" (`dialog-opened(DIALOG_NEW)`); kart dışında saran `Chip` satırı (36 px; seçili; `live-dot` = `is-active`). Detay kartı: ad 17/24 600 + "Şu an farede kullanılıyor" yardımcı (yalnız `selected-on-mouse`); sağda `selected-on-mouse` ise `Pill { tone: 1; text: "Farede etkin" }`, değilse ikincil "Fareye uygula" (`enabled: ShellState.connected`); "Adını değiştir | Kopyala | Sil" (Sil `danger`); altında "DPI için Fare, tuşlar için Tuşlar sayfasını kullanın." (bağlantılar `ShellState.page = 1/2`). Kart "Ne zaman kullanılsın?": "Bu programlardan biri açılınca bu profile geçilir:" + 40 px exe satırları (simge + ad + ✕) + düz "+ Program ekle…"; `SettingRow` "Hiçbir bağlı program açık değilken varsayılan olsun" / `default-hint` + `Toggle` (açıkken pasif: varsayılan kaldırılamaz; aç → `default-clicked`); `SettingRow` "Her zaman bu profili kullan" / "Açıkken oyunlara bakılmaz, hemen uygulanır." + `Toggle` (pin/unpin). Kapalı açılır kart "Gelişmiş": "Geçiş gecikmesi" / "Oyun penceresi kısa süre kapanıp açılırsa gereksiz geçiş olmasın." + `SpinBox` ms (`switch-delay-changed`). `dialog-mode != 0` → `DialogOverlay` (mevcut başlık/metin/hata; silmede tehlikeli dolgulu düğme).
- [ ] **Adım 5:** Test/clippy/build; görsel doğrulama sayfa 3 (çipler sarar, iletişim kutusu açık).
- [ ] **Adım 6: Commit** — `feat(arayüz): Profiller sayfası` + Co-Authored-By.

---

### Görev 7: Ekran sayfası — 3 adımlı akış, gönder çubuğu ve Gelişmiş penceresi

**Files:**
- Modify: `ui/pages/screen.slint`, `src/ui/screen_page.rs`, `src/ui/view.rs`

**Interfaces:**
- Consumes: `StepHeader`, `ClickCard`, `DialogOverlay`, `Pill`, `ProgressBar`, `ShellState.stand`.
- Produces:
  - `view.rs`:
    ```rust
    pub struct Steps { pub step1: i32, pub step2_enabled: bool, pub show_slots: bool, pub send_enabled: bool }
    pub fn screen_steps(ready: bool, has_media: bool, is_gif: bool, stand: bool, busy: bool) -> Steps;
    pub struct SendIn<'a> { pub has_media: bool, pub is_gif: bool, pub stand: bool, pub busy: bool,
        pub erasing: bool, pub progress: u8, pub result: &'a str, pub result_error: bool,
        pub confirm: &'a str, pub slot: u8, pub slot_filled: bool }
    pub fn send_line(i: &SendIn) -> (String, i32);   // ton: 0 uyarı, 1 muted, 2 ok, 3 hata, 4 ilerleme
    pub fn slot_locative(slot1: u8) -> &'static str; // 1..=5 → "'deki" | "'teki"
    pub fn file_info(w: u32, h: u32, contain: bool) -> String;
    ```
  - `ScreenState` ekleri: `in property <int> step1-state; in property <bool> step2-enabled; in property <bool> show-slots; in property <bool> send-enabled; in property <string> send-text; in property <int> send-tone; in property <string> file-info; in-out property <int> overlay;` (0 yok, 1 Gelişmiş, 2 silme onayı; Slint yönetir, Rust `reset_transient`'te 0 yapar). `ScreenThumb.label` "Yuva N"; boşsa görünen metin "boş". `ScreenPage`'in `connected` girdisi kalkar (yerine `ShellState.stand`). Diğer `ScreenState` alanları ve geri çağrılar aynı; `write-info` Gelişmiş penceresine taşınır ve metni `"Bugün {writes_today} yazma · toplam {writes_total}."` olur.
  - Başarılı resim gönderimi sonucu: "✓ Gönderildi. Standın tuşuyla resim ekranına geçin."; silme sonucu "Ekran temizlendi." kalır.

- [ ] **Adım 1: Başarısız testler**

```rust
fn si<'a>() -> SendIn<'a> { SendIn { has_media: true, is_gif: false, stand: true, busy: false, erasing: false,
    progress: 0, result: "", result_error: false, confirm: "", slot: 1, slot_filled: true } }
#[test]
fn screen_steps_rules() {
    let s = screen_steps(true, false, false, true, false);
    assert_eq!((s.step1, s.step2_enabled, s.send_enabled), (1, false, false));
    let p = screen_steps(true, true, false, true, false);
    assert_eq!((p.step1, p.step2_enabled, p.show_slots, p.send_enabled), (2, true, true, true));
    let g = screen_steps(true, true, true, true, false);
    assert_eq!((g.step2_enabled, g.show_slots, g.send_enabled), (false, false, true));
    assert!(!screen_steps(true, true, false, false, false).send_enabled);
    assert!(!screen_steps(true, true, false, true, true).send_enabled);
    assert!(!screen_steps(false, true, false, true, false).send_enabled);
}
#[test]
fn send_line_priorities() {
    let b = SendIn { busy: true, progress: 42, ..si() };
    assert_eq!(send_line(&b), ("Yükleniyor… %42".into(), 4));
    let c = SendIn { confirm: "Bugün 50 yazma oldu.", ..si() };
    assert_eq!(send_line(&c).1, 0);
    let ok = SendIn { result: "✓ Gönderildi. Standın tuşuyla resim ekranına geçin.", ..si() };
    assert_eq!(send_line(&ok).1, 2);
    assert_eq!(send_line(&SendIn { stand: false, ..si() }).0, "Stand bağlı değil; bağlanınca gönderebilirsiniz.");
    assert_eq!(send_line(&SendIn { has_media: false, ..si() }).0, "Önce bir resim seçin.");
    assert_eq!(send_line(&SendIn { is_gif: true, ..si() }).0, "GIF'in tek bir ekranı var; öncekinin yerine geçer.");
    assert_eq!(send_line(&si()).0,
        "⚠ Yuva 2'deki resmin üzerine yazılır. Stand belleği sınırlı yazıma dayanır; sık göndermeyin.");
    assert_eq!(send_line(&SendIn { slot: 2, slot_filled: false, ..si() }).0,
        "Yuva 3 boş. Stand belleği sınırlı yazıma dayanır; sık göndermeyin.");
}
#[test]
fn locative_and_file_info() {
    assert_eq!([1, 2, 3, 4, 5].map(slot_locative), ["'deki", "'deki", "'teki", "'teki", "'teki"]);
    assert_eq!(file_info(1920, 1080, false), "1920×1080 · ortadan kırpıldı");
    assert_eq!(file_info(64, 64, true), "64×64 · tamamı sığdırıldı");
}
```
(`slot` 0 tabanlı yuva dizini; metinde `slot + 1`.)

- [ ] **Adım 2:** FAIL. **Adım 3:** Uygula. `send_line` önceliği: busy (erasing ise "Siliniyor… %N") → confirm → result (hata 3, değilse 2) → stand yok → medya yok → GIF → yuva dolu/boş. `screen_page`: `refresh`/`apply_status`/`set_result`/`set_confirm` sonrası tek `fn sync_send(sh: &Shell)` yeni alanları hesaplar; `check_image` yüklenen resmin boyutunu saklar (`View.picture_size: Cell<Option<(u32, u32)>>`) ve `file-info` yazar; GIF'te `gif-info` + " · gönderimi yaklaşık 2 dakika sürer".
- [ ] **Adım 4:** `screen.slint` §5: başlık sağında `Pill` ("Stand bağlı" ok / "Stand bağlı değil" nötr) + ikincil "Gelişmiş…" (`overlay = 1`). Gövde: sol sabit önizleme (pencere 960×640'ta 256 px, genişlik < 960'ta 192, yükseklik < 640'ta 160; 8–12 px siyah çerçeve; `image-rendering: pixelated`; resim varken altında "Doldur | Tamamı" `Segmented` + ipucu; yükseklik 540'ta ipucu gizli), sağda kayan alan: Adım 1 (`StepHeader number:1 state:step1-state`; medya yokken `ClickCard` icon + "Bilgisayardan resim/GIF seç" / "ya da dosyayı bu pencereye sürükleyip bırakın · PNG, JPG, GIF" → `media-pick`; varken 48 px dosya satırı: ad + `file-info` + düz "Değiştir"), Adım 2 yer tutucusu (mevcut öğe düğmeleri ve düzenleme kutusu burada kalır; Görev 8 yeniler; `step2-enabled` false iken soluk, GIF'te "GIF'e bilgi eklenmez."). Altta tam genişlik sabit gönder çubuğu (kart, iki satır): üst satır 12 px `send-text` (`send-tone` 4 ise `ProgressBar` + metin; `confirm-text` doluyken sağda "Yine de gönder | Vazgeç"); alt satır `StepHeader number:3` · "Yuva" · `show-slots` ise 40 px keskin köşeli 5 küçük resim (seçili 2 px `accent`; boş "boş"), GIF'te bunun yerine aynı satırda metin · sağda birincil büyük "Standa gönder" (`enabled: send-enabled`; busy'de "Gönderiliyor…"; GIF'te `gif-send`, değilse `send`). Gelişmiş (`overlay == 1`, `DialogOverlay card-width: 560px`, başlık "Gelişmiş", alt satır "Çoğu kullanıcının buna ihtiyacı olmaz."): (a) `SettingRow` "Standın saatini bilgisayarla eşitle" + "Şimdi eşitle" (`clock-now`) + `Toggle` (`clock-sync-toggled`); (b) `SettingRow` "Resmi kendiliğinden güncelle" / §5.4 metni + `Toggle` (`auto-toggled`) + altında `write-info`; (c) `SettingRow` "Standdaki her şeyi sil" / "Yaklaşık 55 sn sürer, geri alınamaz." + tehlikeli "Sil…" (`overlay = 2`); "Tamam" kapatır. `overlay == 2`: mevcut silme onay metni ("TÜM resimler ve GIF'ler… 55 saniye… geri alınamaz") + "Vazgeç" (`overlay = 1`) + tehlikeli dolgulu "Sil" (`erase()`, `overlay = 0`).
- [ ] **Adım 5:** Test/clippy/build. Görsel doğrulama sayfa 4: 960×640, 800×640, **800×540** (gönder düğmesi ve 5 yuva görünür, adım alanı kayar, sayfa kaymaz), açık/koyu, Gelişmiş ve silme onayı açık. Cihaz bağlıysa elle: resim seç → yuva seç → gönder (yalnız kullanıcı onayıyla; flash yazar).
- [ ] **Adım 6: Commit** — `feat(arayüz): Ekran sayfası adım akışı ve Gelişmiş penceresi` + Co-Authored-By.

---

### Görev 8: Ekran sayfası — Adım 2 (bilgi çipleri ve düzenleme kutusu)

**Files:**
- Modify: `ui/pages/screen.slint`, `src/ui/screen_page.rs`, `src/ui/model.rs`, `src/ui/view.rs`

**Interfaces:**
- Consumes: Görev 7 `step2-enabled`, `Chip`.
- Produces:
  - `model.rs` (`impl EditState`): `pub fn chip_clicked(&mut self, kind: WidgetKind, text: String)` (eklenmemişse ekler ve seçer; eklenmişse yalnız seçer), `pub fn remove_widget_kind(&mut self, kind: WidgetKind)` (siler; seçiliyse seçim kalkar), `pub fn place_widget(&mut self, x: i16, y: i16)` (seçili öğe), `pub fn nudge_widget(&mut self, dx: i32, dy: i32, w: u16, h: u16)` (`screen_drag(Drag::Move{..}, dx, dy)` ile aynı kırpma). `toggle_widget` kullanılmaz hale gelirse silinir.
  - `view.rs`: `#[derive(Clone, Copy)] pub enum Align { TopLeft, TopRight, BottomLeft, BottomRight, Center }`, `pub fn align_pos(a: Align, w: u16, h: u16) -> (i16, i16)` (128×128 tuval, 4 px pay).
  - `ScreenState` ekleri: `in property <[bool]> widget-selected;` (6 çip), `callback chip-clicked(int); callback chip-removed(int); callback widget-aligned(int);` (0 ↖, 1 ↗, 2 ↙, 3 ↘, 4 ✛), `callback widget-nudged(int, int);`. `widget-toggle` kaldırılır.

- [ ] **Adım 1: Başarısız testler** (`model.rs` ve `view.rs`)

```rust
#[test]
fn chip_click_adds_then_selects_never_removes() {
    let mut st = EditState::new(Config::default());
    st.chip_clicked(WidgetKind::Dpi, String::new());
    assert!(st.has_widget(WidgetKind::Dpi));
    st.chip_clicked(WidgetKind::Date, String::new());
    st.chip_clicked(WidgetKind::Dpi, String::new());
    assert!(st.has_widget(WidgetKind::Dpi) && st.has_widget(WidgetKind::Date));
    assert_eq!(st.widget().map(|(_, w)| w.kind), Some(WidgetKind::Dpi));
    assert_eq!(st.design().unwrap().widgets.iter().filter(|w| w.kind == WidgetKind::Dpi).count(), 1);
    st.remove_widget_kind(WidgetKind::Dpi);
    assert!(!st.has_widget(WidgetKind::Dpi));
    assert!(st.widget().is_none());
}
#[test]
fn nudge_moves_one_pixel_and_stays_visible() {
    let mut st = EditState::new(Config::default());
    st.chip_clicked(WidgetKind::Dpi, String::new());
    st.place_widget(10, 10);
    st.nudge_widget(1, -1, 30, 12);
    assert_eq!(st.widget().map(|(_, w)| (w.x, w.y)), Some((11, 9)));
    st.place_widget(127, 127);
    st.nudge_widget(50, 50, 30, 12);
    let (_, w) = st.widget().unwrap();
    assert!(w.x < 128 && w.y < 128);
}
```
```rust
#[test]
fn align_positions() {
    assert_eq!(align_pos(Align::TopLeft, 30, 12), (4, 4));
    assert_eq!(align_pos(Align::TopRight, 30, 12), (94, 4));
    assert_eq!(align_pos(Align::BottomLeft, 30, 12), (4, 112));
    assert_eq!(align_pos(Align::BottomRight, 30, 12), (94, 112));
    assert_eq!(align_pos(Align::Center, 30, 12), (49, 58));
}
```

- [ ] **Adım 2:** FAIL. **Adım 3:** Uygula. `screen_page`: `chip-clicked(i)` → `KINDS[i]`, Yazı için metin "Metin"; `widget-aligned(i)` → seçili öğenin `bounds` (w, h) → `align_pos` → `place_widget`; `widget-nudged(dx, dy)` → `nudge_widget` + `redraw`. `refresh` `widget-selected` yazar.
- [ ] **Adım 4:** `screen.slint` Adım 2 (`StepHeader number:2 tag:"İsteğe bağlı"`, `step2-enabled` değilse state 3 ve soluk): altı `Chip` "Pil %", "Pil çubuğu", "DPI", "Profil", "Tarih", "Yazı" (`added: widget-on[i]`, `selected: widget-selected[i]`, `removable: widget-on[i]`); yardımcı "Önizlemede sürükleyerek taşıyın. Her öğe bir kez eklenir."; seçim varken düzenleme kutusu: satır 1 "Seçili öğe · ad · Boyut [SpinBox] · 7 renk karesi", satır 2 "Konum · ↖ ↗ ↙ ↘ ✛ · ipucu (ok tuşları 1 px) · Kaldır" (`widget-delete`), Yazı seçiliyse satır 3 tam genişlik `TextField` (`widget-text-edited`). Önizleme: seçili öğe çerçevesi (`sel-*`), `FocusScope` ok tuşları → `widget-nudged(±1, 0 | 0, ±1)`; tıklama odak verir. Seçim yapılınca düzenleme kutusu kayan alanda görünür kalır (gerekirse `ScrollView.viewport-y` ayarı). "Özelleştir" başlığı, "Saat eklenmez…" notu kalkar.
- [ ] **Adım 5:** Test/clippy/build; görsel doğrulama sayfa 4 (öğe eklenmiş, seçili, Yazı seçili; 800×540). Sürükleme akıcı (ölçeklenmiş arka plan önbellekte; her harekette yalnız öğe katmanı yeniden çizilir — mevcut `Renderer` önbelleği korunur).
- [ ] **Adım 6: Commit** — `feat(arayüz): Ekran adım 2 bilgi çipleri, hizalama ve ok tuşları` + Co-Authored-By.

---

### Görev 9: Bildirimler sayfası

**Files:**
- Modify: `ui/pages/battery.slint`, `src/ui/battery_page.rs`

**Interfaces:**
- Consumes: kit, `Chip` (`removable`).
- Produces: `BatteryState`'ten `autostart` ve `autostart-toggled` **kaldırılır**; `AboutState`'e `in-out property <bool> autostart; callback autostart-toggled(bool);` eklenir ve henüz eski olan AboutPage'in başına tek `SettingRow` "Windows açılınca başlat" + `Toggle` konur (Görev 10 bunu yeni Başlatma kartına taşır). Diğer alanlar aynı.

- [ ] **Adım 1:** Mevcut `model.rs` eşik/OSD testleri değişmeden geçer (`cargo test -p apexpanel threshold osd`) — bu görev yalnız görünümdür; yeni saf mantık yok.
- [ ] **Adım 2:** `battery.slint` §4.6: başlık "Bildirimler" / "Pil uyarıları ve DPI değişince ekranda çıkan gösterge."; Kart "Pil uyarısı": `SettingRow` "Pil azalınca bildir" / "Şarj aşağıdaki seviyelere düşünce Windows bildirimi gelir." + `Toggle`; açıkken tek blok: "Uyarı seviyeleri" / "Şarj bu seviyelere düşünce uyarılır. En fazla 4 seviye." ve altında tek sıra `Chip` "%20 ✕" (`removable` → `threshold-removed`) + sağda 64 px `SpinBox` · "%" · "Ekle" (`can-add-threshold`). Kart "DPI göstergesi": "DPI değişince ekranda göster" / §7 metni + `Toggle`; açıkken "Ne kadar kalsın?" `SpinBox` 500–5000 "ms", "Nerede görünsün?" `Segmented ["Alt orta", "Üst orta", "Orta"]`.
- [ ] **Adım 3:** `battery_page.rs` autostart bağlamasını `about_page.rs`'e taşı (`AboutState.autostart`, `on_autostart_toggled` → `st.set_autostart`).
- [ ] **Adım 4:** Test/clippy/build; görsel doğrulama sayfa 5.
- [ ] **Adım 5: Commit** — `feat(arayüz): Bildirimler sayfası` + Co-Authored-By.

---

### Görev 10: Uygulama sayfası ve eski bileşenlerin temizliği

**Files:**
- Modify: `ui/pages/about.slint`, `src/ui/about_page.rs`, `src/ui/model.rs` (`backup_label`), `ui/widgets.slint`, `ui/theme.slint`, `ui/app.slint`

**Interfaces:**
- Consumes: `DialogOverlay`, `Pill`, `ShellState.background-running`, `ShellState.version`.
- Produces:
  - `AboutState`: yeni `callback uninstall-clicked();` (`autostart`/`autostart-toggled` Görev 9'dan gelir; diğerleri mevcut).
  - `model::backup_label` biçimi: `"14 Ara 2026, 21:07"` (ay kısaltmaları `Oca Şub Mar Nis May Haz Tem Ağu Eyl Eki Kas Ara`); kalıba uymayan ad ve "Henüz yedek alınmadı" aynı.
  - `uninstall-clicked` → `std::process::Command::new(current_exe()).args([KALDIR_ARG, "--ayardan"]).spawn()`; `KALDIR_ARG` release'de `"--kaldir"`, debug'da `"--kaldir-deneme"` (Görev 12'ye kadar debug'da etkisiz).
  - Silinenler: `widgets.slint`'ten `Tab, Page, PageHeader, SettingRow, Section, Card, CardTitle, DashedAdd`; `Theme.strip`. Hiçbir sayfa bunları kullanmaz.

- [ ] **Adım 1: Başarısız test** (`model.rs` mevcut `backup_label` testini güncelle)

```rust
#[test]
fn backup_label_uses_month_names() {
    assert_eq!(backup_label(Some(r"C:\x\backup-20261214-210700.json")), "14 Ara 2026, 21:07");
    assert_eq!(backup_label(Some("backup-20260105-090500.json")), "05 Oca 2026, 09:05");
    assert_eq!(backup_label(Some("yedek.json")), "yedek.json");
    assert_eq!(backup_label(None), "Henüz yedek alınmadı");
    assert_eq!(backup_label(Some("backup-20261314-210700.json")), "backup-20261314-210700.json");
}
```
(Ay 1–12 dışıysa ad olduğu gibi döner.)

- [ ] **Adım 2:** FAIL. **Adım 3:** Uygula.
- [ ] **Adım 4:** `about.slint` §4.7: başlık "Uygulama" / "Başlatma, yedek ve program bilgileri."; Kart "Başlatma": "Windows açılınca başlat" + `Toggle`; "Arka plan hizmeti" / "Ayarları fareye uygular; pil ve DPI göstergesi de onunla çalışır." + `Pill` ("Çalışıyor" ok / "Çalışmıyor" nötr) + "Başlat" (yalnız çalışmıyorken etkin). Kart "Yedek": "Son yedek: " + `backup-label` / "İlk yazmadan önce alınan fare ayarları." + "Yedekten geri yükle…" → `DialogOverlay` ("Farenin ayarları ve tuşları yedekteki hâline döner. Bu işlem bir dakika kadar sürebilir." · Vazgeç · birincil "Geri yükle"); sürerken düğme "Geri yükleniyor…". Kart "Hakkında": "ApexPanel " + `ShellState.version` + " — AJ159 APEX için hafif, resmî olmayan ayar programı. Ajazz ile bağlantılı değildir."; `SettingRow` "ApexPanel'i kaldır" / "Ayarlarınız ve yedek silinmez." + tehlikeli "Kaldır…" (`uninstall-clicked`).
- [ ] **Adım 5:** Eski bileşenleri sil; `cargo build` hatasız (kullanan kalmadığının kanıtı).
- [ ] **Adım 6:** Test/clippy/build; görsel doğrulama sayfa 6 + tüm 7 sayfa 800×540 açık/koyu tek tur.
- [ ] **Adım 7: Commit** — `feat(arayüz): Uygulama sayfası; eski düzen bileşenleri kaldırıldı` + Co-Authored-By.

---

### Görev 11: Kurulum ve kaldırma mantığı (seçenekler, algılama, ilerleme adımları)

**Files:**
- Modify: `src/install.rs`, `Cargo.toml` (crate: `windows-sys` özelliklerine `"Win32_System_Com"`)

**Interfaces:**
- Consumes: `autostart::{set, is_set}`, `config::app_dir`, mevcut `close_running`, `create_shortcut`, `register_uninstall`, `remove_dir_later`.
- Produces (`install.rs`, `pub(crate)`):
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct InstallOptions { pub autostart: bool, pub start_menu: bool, pub desktop: bool }
  #[derive(Debug, Clone, PartialEq)]
  pub enum Existing { Fresh, Update { from: Option<String> } }
  pub struct Detected { pub existing: Existing, pub options: InstallOptions, pub dir: PathBuf }
  pub fn detect() -> Result<Detected, String>;
  fn classify(display_version: Option<String>, exe_exists: bool) -> Existing;
  pub fn update_text(from: Option<&str>, to: &str) -> String;
  fn set_autostart_text(text: Option<&str>, on: bool) -> Option<String>;   // enable_autostart'ın yerine
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub enum Phase { Closing, Copying, Shortcuts, Registering }
  impl Phase { pub fn text(self) -> &'static str; pub fn percent(self) -> u8; }
  pub fn install_with(source: &Path, opts: &InstallOptions, progress: &dyn Fn(Phase)) -> Result<PathBuf, String>; // kurulu exe yolu
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct UninstallOptions { pub delete_settings: bool }
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub enum UPhase { Closing, Shortcuts, Files }
  impl UPhase { pub fn text(self) -> &'static str; pub fn percent(self) -> u8; }
  pub fn uninstall_with(opts: &UninstallOptions, progress: &dyn Fn(UPhase)) -> Result<(), String>;
  pub fn open_settings(target: &Path) -> Result<(), String>;   // target --ui
  ```
  Metinler: `Phase` → "Çalışan ApexPanel kapatılıyor…" 10, "Dosyalar kopyalanıyor…" 40, "Kısayollar oluşturuluyor…" 70, "Windows Uygulamalar listesine kaydediliyor…" 90. `UPhase` → "Çalışan ApexPanel kapatılıyor…" 15, "Kısayollar ve başlatma kaydı siliniyor…" 50, "Program dosyaları kaldırılıyor…" 85.
  Davranış: `install_with` mevcut `install()` sırasını izler (soru kutusu yok): kapat → kopyala/Zone.Identifier/eski betikler → `config.toml`'a `set_autostart_text(.., opts.autostart)` (değişiklik varsa yazılır) → Başlat menüsü kısayolu `start_menu` ise oluşturulur, değilse varsa silinir; masaüstü (`desktop_shortcut_path()`: `SHGetKnownFolderPath(FOLDERID_Desktop)` + `CoTaskMemFree`) aynı → `autostart::set(false, ..)` → `register_uninstall` → arka planı başlatır (`--ui` başlatmaz). `uninstall_with`: kapat → Run kaydı + iki kısayol + Uygulamalar kaydı → `delete_settings` ise `remove_dir_all(config::app_dir())` (hata → `Err("Ayar klasörü silinemedi: {e}")`, program kaldırması yine tamamlanır ve sonra hata döner) → `remove_dir_later`. `detect`: `UNINSTALL_KEY`'deki `DisplayVersion` (`RegGetValueW`, `RRF_RT_REG_SZ`), kurulu exe varlığı; güncellemede seçenekler `autostart::is_set(target)`, iki kısayolun varlığı; ilk kurulumda `{ autostart: true, start_menu: true, desktop: false }`.
  `handle()` bu görevde: kurulum → (eski) MessageBox sorusu → `install_with(.., &detect()?.options, &|_| {})` → 500 ms → `open_settings`; kaldırma → (eski) soru → `uninstall_with(&UninstallOptions { delete_settings: false }, &|_| {})` → mevcut bitti iletisi. Görev 12 bunları sihirbazla değiştirir; `message()` geri düşüş için kalır.

- [ ] **Adım 1: Başarısız testler**

```rust
#[test]
fn classify_existing_install() {
    assert_eq!(classify(None, false), Existing::Fresh);
    assert_eq!(classify(Some("0.2.5".into()), true), Existing::Update { from: Some("0.2.5".into()) });
    assert_eq!(classify(None, true), Existing::Update { from: None });
    assert_eq!(classify(Some("0.2.5".into()), false), Existing::Update { from: Some("0.2.5".into()) });
    assert_eq!(classify(Some("  ".into()), true), Existing::Update { from: None });
}
#[test]
fn update_text_uses_turkish_suffixes() {
    assert_eq!(update_text(Some("0.2.5"), "0.3.0"), "Sürüm 0.2.5'ten 0.3.0'a güncellenecek. Ayarlarınız korunur.");
    assert_eq!(update_text(Some("0.2.1"), "0.3.2"), "Sürüm 0.2.1'den 0.3.2'ye güncellenecek. Ayarlarınız korunur.");
    assert_eq!(update_text(Some("0.2.6"), "0.3.9"), "Sürüm 0.2.6'dan 0.3.9'a güncellenecek. Ayarlarınız korunur.");
    assert_eq!(update_text(Some("0.3.0"), "0.3.0"), "Sürüm 0.3.0 yeniden kurulacak. Ayarlarınız korunur.");
    assert_eq!(update_text(None, "0.3.0"), "Kurulu ApexPanel 0.3.0 sürümüne güncellenecek. Ayarlarınız korunur.");
    assert_eq!(update_text(Some("0.2.10"), "0.3.40"), "Sürüm 0.2.10'dan 0.3.40'a güncellenecek. Ayarlarınız korunur.");
}
#[test]
fn autostart_text_variants() {
    assert_eq!(set_autostart_text(None, true), None);
    assert_eq!(set_autostart_text(None, false).as_deref(), Some("autostart = false\n"));
    assert_eq!(set_autostart_text(Some("a = 1\r\nautostart = false\r\nb = false\r\n"), true).as_deref(),
               Some("a = 1\r\nautostart = true\r\nb = false\r\n"));
    assert_eq!(set_autostart_text(Some("autostart=true"), false).as_deref(), Some("autostart=false"));
    assert_eq!(set_autostart_text(Some("autostart = true\n"), true), None);
    assert_eq!(set_autostart_text(Some("x = false\n"), true), None);
    assert_eq!(set_autostart_text(Some("x = 1\n[battery]\nnotify = true\n"), false).as_deref(),
               Some("autostart = false\nx = 1\n[battery]\nnotify = true\n"));
}
#[test]
fn phase_texts_and_order() {
    let p = [Phase::Closing, Phase::Copying, Phase::Shortcuts, Phase::Registering];
    assert!(p.windows(2).all(|w| w[0].percent() < w[1].percent()));
    assert_eq!(Phase::Registering.text(), "Windows Uygulamalar listesine kaydediliyor…");
    assert_eq!(UPhase::Files.text(), "Program dosyaları kaldırılıyor…");
}
```
Sonek kuralı (`update_text` iç yardımcıları): son sayı bileşeninin okunuşu belirler; birler basamağı (onlar basamağı 0 değilse ve birler 0 ise onlar okunur): 0 sıfır `'dan/'a`, 1 bir `'den/'e`, 2 iki `'den/'ye`, 3 üç `'ten/'e`, 4 dört `'ten/'e`, 5 beş `'ten/'e`, 6 altı `'dan/'ya`, 7 yedi `'den/'ye`, 8 sekiz `'den/'e`, 9 dokuz `'dan/'a`; onlar 10 `'dan/'a`, 20 `'den/'ye`, 30 `'dan/'a`, 40 `'tan/'a`, 50 `'den/'ye`, 60 `'tan/'a`, 70 `'ten/'e`, 80 `'den/'e`, 90 `'dan/'a`. `set_autostart_text`: ilk `autostart = <true|false>` satırının değeri değiştirilir (aynıysa `None`); satır yoksa ve `on` false ise başa `autostart = false\n` eklenir; `on` true ise `None` (varsayılan zaten açık).

- [ ] **Adım 2:** FAIL. **Adım 3:** Uygula; `enable_autostart` ve testini sil (yerine yukarıdaki test). Mevcut `installer_is_recognized_by_name`, `uninstall_command_quotes_the_path` geçmeye devam eder.
- [ ] **Adım 4:** Test/clippy/build. Elle doğrulama bu görevde **yapılmaz** (gerçek kurulum kullanıcının kurulu kopyasını değiştirir); Görev 13'te kullanıcı onayıyla.
- [ ] **Adım 5: Commit** — `feat(kurulum): seçenekli kurulum/kaldırma adımları ve güncelleme algılama` + Co-Authored-By.

---

### Görev 12: Kurulum ve kaldırma sihirbazı (Slint)

**Files:**
- Create: `ui/setup.slint`, `src/setup.rs`, `assets/logo-128.png`
- Modify: `ui/app.slint` (`export { SetupWindow, SetupState } from "setup.slint";` — Slint dışa aktarılan her `Window` bileşeni için Rust türü üretir; `build.rs` değişmez), `src/install.rs` (`handle`, argümanlar), `src/main.rs` (`mod setup;`), `src/ui/mod.rs` (`pub(crate) fn font_families`, `pub(crate) fn pencere_simgesi` genelleştirme), `tools/logo/logo.py` (128 px PNG çıktısı)

**Interfaces:**
- Consumes: Görev 11 imzalarının tümü; `apex_hid::guard::{original_driver_running, leftover_helper_only, terminate_helpers, KillError}`; kit (`SettingRow`, `Banner`, `ProgressBar`), `Theme`.
- Produces:
  - `ui/setup.slint`:
    ```slint
    export global SetupState {
        in property <int> mode;              // 0 kurulum, 1 kaldırma
        in-out property <int> page;          // kurulum: 0 hoş geldiniz, 1 seçenekler, 2 kuruluyor, 3 bitti, 4 hata
                                             // kaldırma: 0 onay, 1 kaldırılıyor, 2 bitti, 3 hata
        in property <string> version;
        in property <bool> update;
        in property <string> update-text;
        in property <string> install-dir;
        in-out property <bool> opt-autostart;
        in-out property <bool> opt-start-menu;
        in-out property <bool> opt-desktop;
        in-out property <bool> opt-open: true;
        in-out property <bool> opt-delete-settings: false;
        in property <bool> from-settings;
        in property <bool> driver-running;
        in property <bool> driver-leftover;
        in property <string> driver-error;
        in property <float> progress;        // 0..1
        in property <string> step-text;
        in property <string> error-text;
        callback start();                    // "Kur" / "Kaldır"
        callback retry();
        callback finish();                   // "Bitir" / "Kapat"
        callback cancel();                   // "İptal" / "Vazgeç"
        callback kill-driver();
    }
    export component SetupWindow inherits Window { }   // 660×480 sabit; başlık mode'a göre "ApexPanel Kurulumu" / "ApexPanel Kaldırma"
    ```
    "İleri"/"Geri" 0↔1 geçişi Slint içinde (`page`), "Kur" → `start()`.
  - `install.rs`: `#[derive(Debug, PartialEq)] pub enum SetupMode { Install { dry: Option<bool> }, Uninstall { from_settings: bool, dry: Option<bool> } }` (`dry`: `None` gerçek, `Some(false)` deneme-başarılı, `Some(true)` deneme-hata); `fn mode_from_args(args: &[String], exe_is_installer: bool) -> Option<SetupMode>` — `--kaldir`, `--kur`, `--ayardan`, yalnız debug'da `--kur-deneme[=hata]`, `--kaldir-deneme[=hata]`. `handle()` → `setup::run(mode)`; `setup::run` `Err` dönerse (pencere açılamadı) Görev 11'deki MessageBox akışı çalışır.
  - `src/setup.rs`: `pub fn run(mode: install::SetupMode, source: &Path) -> Result<(), String>`; saf `fn close_allowed(mode: i32, page: i32) -> bool` (ilerleme sayfasında `false`).
  - Pencere başlığı asla tam "ApexPanel" değildir (`close_running` o başlığı kapatır).

- [ ] **Adım 1: Başarısız testler**

```rust
// install.rs
fn args(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }
#[test]
fn setup_mode_from_args() {
    assert_eq!(mode_from_args(&args(&[]), false), None);
    assert_eq!(mode_from_args(&args(&["--ui"]), false), None);
    assert_eq!(mode_from_args(&args(&[]), true), Some(SetupMode::Install { dry: None }));
    assert_eq!(mode_from_args(&args(&["--kur"]), false), Some(SetupMode::Install { dry: None }));
    assert_eq!(mode_from_args(&args(&["--kaldir", "--ayardan"]), true),
               Some(SetupMode::Uninstall { from_settings: true, dry: None }));
    #[cfg(debug_assertions)]
    {
        assert_eq!(mode_from_args(&args(&["--kur-deneme=hata"]), false), Some(SetupMode::Install { dry: Some(true) }));
        assert_eq!(mode_from_args(&args(&["--kaldir-deneme"]), false),
                   Some(SetupMode::Uninstall { from_settings: false, dry: Some(false) }));
    }
}
// setup.rs
#[test]
fn close_blocked_only_while_working() {
    assert!(close_allowed(0, 0) && close_allowed(0, 1) && close_allowed(0, 3) && close_allowed(0, 4));
    assert!(!close_allowed(0, 2));
    assert!(close_allowed(1, 0) && !close_allowed(1, 1) && close_allowed(1, 2));
}
```

- [ ] **Adım 2:** FAIL. **Adım 3:** `mode_from_args`, `close_allowed` yaz; `handle()` yeniden bağla.
- [ ] **Adım 4:** `assets/logo-128.png`: `tools/logo/logo.py`'ye 128 px PNG çıktısı ekleyip üret (yoksa mevcut `.ico`'nun 128'lik karesini çıkar); `setup.slint` `@image-url("../assets/logo-128.png")` 64 px gösterir (tek `Image`).
- [ ] **Adım 5:** `setup.slint` §6 birebir metinlerle: sol panel 200 px (`Theme.side`, sağda 1 px `line`): logo, "ApexPanel" 17/22 600, "Sürüm " + version, dikey adım listesi (kurulum: Hoş geldiniz · Seçenekler · Kurulum · Bitti; kaldırma: Onay · Kaldırma · Bitti; 22 px numara; geçmiş yeşil ✓, şimdiki `accent` kenar + 600, gelecek `muted`). Sağ: gövde (yan 32, üst 28, başlık 22 px) + 56 px alt çubuk (`Theme.side`, üstte 1 px `line`; solda düz "İptal", sağda ikincil "Geri" + birincil ana düğme; ilerlemede yalnız devre dışı "Kuruluyor…"/"Kaldırılıyor…"). Ekranlar: Hoş geldiniz (güncellemede başlık "ApexPanel'i güncelle" + `update-text`; madde işaretleri; `warn-bg` kutu; `driver-running` → ek uyarı "Orijinal Ajazz programı (iot_driver) şu an çalışıyor. Kurulumdan önce kapatmanız önerilir." + `driver-leftover` ise "Programı kapat" (`kill-driver`), değilse yalnız metin; `driver-error` altında), Seçenekler (salt okunur `install-dir` kutusu 36 px kırpmalı; üç `SettingRow` + sağa hizalı `Toggle`; dipnot), Kuruluyor (8 px `ProgressBar` + `step-text` solda, "%N" sağda), Bitti (yeşil 56 px daire ✓, metinler, `SettingRow` "ApexPanel ayarlarını şimdi aç" + `Toggle opt-open`, "Bitir"), Hata (kırmızı 56 px daire ✕, "Kurulum tamamlanamadı", `error-text`, "ApexPanel'i tepsiden kapatıp yeniden deneyin. Hiçbir ayarınız değişmedi.", "Kapat" · birincil "Yeniden dene"). Kaldırma: onay (yeşil bilgi kutusu; `opt-delete-settings` açılınca kutu `warn-bg` ve metin "Ayarlarınız ve fare yedeği de silinecek. Bu işlem geri alınamaz."; `from-settings` ise "Ayar penceresinden başlattığınız için kaldırma sırasında ayar penceresi kapanır."; "Vazgeç" · tehlikeli dolgulu "Kaldır"), kaldırılıyor, bitti ("ApexPanel kaldırıldı"; seçime göre "Ayarlarınız ve fare yedeği de silindi." / "Ayar klasörünüz silinmedi: %APPDATA%\ApexPanel"; "Fare, orijinal Ajazz programıyla yine kullanılabilir."; "Kapat"), hata (aynı kalıp, başlık "Kaldırma tamamlanamadı").
- [ ] **Adım 6:** `setup.rs`: pencereyi kur (font/simge yardımcıları, `install::detect()` → `update`, `update-text`, `install-dir`, seçenekler); `on_close_requested` → `close_allowed` değilse `KeepWindowShown`; `start` → sayfa 2 (kaldırmada 1), `std::thread::spawn` içinde `install_with`/`uninstall_with` (deneme kipinde her adım 400 ms uyuyan sahte çalıştırıcı, `Some(true)` son adımda `Err("Program kopyalanamadı: deneme hatası (hata 32)")`); her `Phase` `slint::invoke_from_event_loop` ile `step-text`/`progress` yazar; sonuç sayfa 3/4 (kaldırmada 2/3); `retry` → aynı iş; `finish` → kurulumda `opt-open` ise `open_settings(target)` (deneme kipinde başlatma yok), sonra pencereyi kapat; `cancel` → kapat, hiçbir şey değişmez. Hoş geldiniz sayfasındayken 2 sn'lik `slint::Timer` `original_driver_running()`/`leftover_helper_only()` yoklar; `kill-driver` → `terminate_helpers()`; `UiRunning` → `driver-error` "Orijinal Ajazz programının penceresi açık; önce onu kapatın.", `Failed` → "Süreç kapatılamadı. Görev Yöneticisi'nden iot_driver sürecini sonlandırın.". Arka plan süreci bu modüle hiç girmez.
- [ ] **Adım 7:** Test/clippy/build. Görsel doğrulama (deneme kipi, sistemde hiçbir şey değişmez): `target\debug\apexpanel.exe --kur-deneme`, `--kur-deneme=hata`, `--kaldir-deneme --ayardan`; her sayfa `yakala.ps1 -Baslik "ApexPanel Kurulumu"` / `"ApexPanel Kaldırma"` ile alınır, maketin Kurulum/Kaldırma görünümleriyle (açık/koyu) karşılaştırılır. Kapatma düğmesi ilerlemede işlemez. Ayar penceresinden (debug) "Kaldır…" deneme sihirbazını açar.
- [ ] **Adım 8: Commit** — `feat(kurulum): Slint kurulum ve kaldırma sihirbazı` + Co-Authored-By.

---

### Görev 13: Sürüm 0.3.0, belgeler ve ölçümler

**Files:**
- Modify: `crates/apexpanel/Cargo.toml` (`version = "0.3.0"`), `Cargo.lock`, `docs/ROADMAP.md`, `README.md`, `tools/paket/KULLANIM.md` (kurulum/kaldırma anlatımı varsa)

**Interfaces:**
- Consumes: tüm görevler.
- Produces: sürüm `0.3.0` (`CARGO_PKG_VERSION`: kenar çubuğu, Uygulama, sihirbaz, `DisplayVersion`).

- [ ] **Adım 1:** Sürümü yükselt; `cargo build -p apexpanel` (Cargo.lock güncellenir); `cargo test -p apexpanel` ve `cargo clippy --workspace --all-targets -- -D warnings` temiz.
- [ ] **Adım 2: Arka plan RAM ölçümü (kabul ölçütü §11.5).** Kullanıcının tepsideki ApexPanel'i kapatılmadan ölçülemez (tek örnek kilidi) — ana oturum kullanıcıdan izin alır. v0.2.5: `git worktree add ..\ApexPanel-v025 c6c53be` → `cargo build --release --manifest-path ..\ApexPanel-v025\Cargo.toml`. Bu daldan `cargo build --release`. İki sürüm **art arda aynı oturumda**, sırayla 2'şer kez (v0.2.5, v0.3.0, v0.2.5, v0.3.0): exe'yi argümansız başlat, 120 sn boşta bekle, `Get-Counter '\Process(apexpanel)\Working Set - Private' -SampleInterval 5 -MaxSamples 12` ortalaması, tepsiden Çıkış. Geçme: v0.3.0 ortalaması ≤ v0.2.5 ortalaması + aynı sürümün iki koşusu arasındaki fark (gürültü). Worktree sonra `git worktree remove`.
- [ ] **Adım 3: Pencere RAM.** Release `--ui`, tüm sayfalar gezilir, Ekran'da resim seçilip öğe sürüklenir: özel çalışma kümesi < 50 MB; pencere kapanınca süreç biter. Sihirbaz: release `apexpanel.exe --kaldir` onay sayfasında beklerken ölçülür (sonra "Vazgeç"; hiçbir şey değişmez) → özel çalışma kümesi < ayar penceresininki.
- [ ] **Adım 4: 800×540 sığma.** Debug `--boyut=800x540` ile 7 sayfa + Gelişmiş + silme onayı, açık ve koyu: hiçbir denetim kesilmez, Ekran'da "Standa gönder" ve 5 yuva görünür. Simge kod noktaları (E962, E7ED) Windows 11'de gözle doğrulanır; görünmeyenler basit `Text` simgesine çevrilir.
- [ ] **Adım 5: Gerçek kurulum (kullanıcı onayıyla).** Release exe `ApexPanel-Kurulum.exe` adıyla kopyalanıp çalıştırılır: güncelleme algılanır ("0.2.5'ten 0.3.0'a"), seçenekler mevcut duruma göre gelir, kurulum biter, "Bitir" ayarları açar; Uygulama > "Kaldır…" sihirbazı açar ("Vazgeç" ile çıkılır).
- [ ] **Adım 6:** `docs/ROADMAP.md`'ye `**v0.3.0 (arayüz yeniden tasarımı ve kurulum sihirbazı, 2026-12-..):**` paragrafı (sol menü + 7 sayfa, Ekran 3 adım + Gelişmiş, sihirbaz, yeni `via_receiver` durum alanı, ölçümler sayılarla, tasarım ve plan bağlantıları; açık kalanlar). `README.md`: özellik adları §7 sözlüğüne, Kurulum bölümü sihirbazı anlatır, kaldırma "Uygulama > ApexPanel'i kaldır… ya da Windows Ayarlar > Uygulamalar".
- [ ] **Adım 7: Commit** — `chore: sürüm 0.3.0; yol haritası, README ve ölçümler` + Co-Authored-By.

---

## Öz denetim notları

- Kapsam: §2 → G2; §3 → G1/G2; §4.1–4.7 → G3–G10; §5 → G7/G8; §6 → G11/G12; §7 sözlüğü sayfa görevlerinde birebir; §8 taşınanlar ilgili sayfa görevlerinde; §9 ölçüm/800 px → G13; §10 Slint kuralları Global Constraints'te; §11.2 → G2 (`via_receiver`); §11.3 → G2 (`Apply`, Yeniden dene/Geri al); §11.4 → G2/G7; §11.5 → G12/G13; §11.6 → G11; §11.7 → görev sırası.
- Tür tutarlılığı: `ShellState` alanları G2'de tanımlı, G4 yalnız `strip-text`/`strip-activate` ekler; `apply_profile`/`send_pin` G3'te açılır, G4/G6 kullanır; `slider_to_dpi(i32) -> u32` G4 testleri ve `stage-slid(int, int)` ile uyumlu; `SetupState.page` numaraları G12 testleriyle (`close_allowed`) aynı.
