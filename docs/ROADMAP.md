# ApexPanel yol haritası

Tasarım: [docs/superpowers/specs/2026-12-13-apexpanel-design.md](superpowers/specs/2026-12-13-apexpanel-design.md)
Her faz kendi sohbetinde yürür (`Faz N: <ad>`). Her fazın planı `docs/superpowers/plans/` altında olur.

| Faz | Ad | İçerik | Durum |
|---|---|---|---|
| 1 | Protokol ve çekirdek | Rust kurulumu, workspace, paket/sağlama/güvenlik katmanı, HID erişimi, `apexprobe` keşif aracı, yalnızca okuma ile protokol doğrulama, ayar yedeği | Tamamlandı (2026-12-13) |
| 2 | Arka plan parçası | Ayar yazma, tepsi simgesi, pil uyarısı, DPI göstergesi, oyuna göre profil, Windows açılışı, orijinal program algılama | Tamamlandı (2026-12-13) |
| 3 | Ayar penceresi | Slint arayüzü (`--ui`), boru ile arka plana bağlantı, DPI/tarama hızı/tuş/debounce/uyku/kaldırma mesafesi, profil ve oyun bağlama ekranları | Tamamlandı (2026-12-14) |
| 4 | Stand ekranı | Ortak çizim crate'i, resim/GIF yükleme, canlı pano ve sürükle-bırak düzenleyici, önizleme, saat eşitleme | Tamamlandı (2026-12-14); cihazda elle denendi |
| 5 | Son rötuş ve ölçüm | RAM/CPU/boyut ölçümleri, tüm dal incelemesi, sürüm paketi | Tamamlandı (2026-12-14) |

**Faz 1 sonucu:** Röle akışı çözüldü (orijinal programın trafiği Frida ile kaydedildi). Pil F7 durumunun `[2]` baytından okunuyor, DPI bildirimi MI_01 COL04'te var. Ayrıntılar [protocol.md](protocol.md). Faz 2 planı bu bulgulara göre yazılır.

**Faz 2 sonucu:** `apexpanel.exe` arka plan parçası saf Win32 ile yazıldı, 4 iş parçacığı çalışıyor: hub, aygıt işçisi, DPI dinleyici, boru. Yazma yalnızca 5/83/84 komutlarına açık; her SET'ten önce orijinal sürücü taze denetlenir, ilk yazmadan önce yedek alınır, değişiklik yoksa SET gönderilmez, her yazma geri okumayla doğrulanır. Dahili profil yuvaları: varsayılan profil yuva 0, oyun profilleri yuva 1. Ölçüm (release, 2026-12-13): boşta özel çalışma kümesi 1,25 MB, CPU %0 (70 sn), exe ~670 KB; orijinal sürücü benzetimi 3,6 sn'de algılandı, kapanınca ~4,6 sn'de yeniden bağlandı. Faz 3 arayüzü `\\.\pipe\ApexPanel` (satır başına JSON; komutlar status, get_config, set_config, apply_profile, pin, read_mouse, restore_backup). Plan: [2026-12-13-faz2-arka-plan.md](superpowers/plans/2026-12-13-faz2-arka-plan.md).
- Faz 3'e kalanlar: kablolu farede yazma doğrulanmadı (kapalı), tuş matrisi yazma, keşif aracında yedek denetiminin sıkılaştırılması.

**Faz 3 sonucu:** `apexpanel.exe --ui` Slint (fluent, yazılım çizici) ayar penceresi; tepsi simgesine sol tık ya da menüdeki "Ayarlar…" açar, açıksa öne getirir. Pencere cihaza dokunmaz, `\\.\pipe\ApexPanel` üzerinden çalışır (yeni komut `read_keys`, durumda `last_error`). Sayfalar: Fare (DPI kademeleri, tarama hızı, debounce 2–10 ms, kaldırma mesafesi Düşük/Orta/Yüksek, açı yakalama, 2.4G uyku süresi), Tuşlar (6 tuş; fare tuşları, tekerlek, DPI işlevleri, klavye + değiştirici, medya ve Windows kısayolları; makro hariç; sol tık her zaman korunur), Profiller (oluştur, kopyala, yeniden adlandır, sil, varsayılan, sabitle, oyun exe bağları), Pil ve gösterge, Yedek ve hakkında (yedekten geri yükleme). Tuş matrisi protokolü (80/208) çözüldü ve cihazda doğrulandı; yazma geri okumalı, sol tık iki aşamalı korunur, her yuvanın özgün matrisi yedeğe eklenir. Kablolu ayar yazımı `wired-write` bayrağıyla (varsayılan kapalı), doğrulaması `apexprobe wired-check --yaz` ile yapılır; kabloluda tuş matrisi (80) yazılmaz. Ölçüm (release, 2026-12-14): arka plan boşta 1,55 MB özel çalışma kümesi, 60 sn'de 62 ms CPU; pencere açıkken 5,3–5,5 MB; exe ~9 MB; pencere kapanınca süreç hemen biter. Plan: [2026-12-13-faz3-ayar-penceresi.md](superpowers/plans/2026-12-13-faz3-ayar-penceresi.md).
- Kablolu farede `wired-check --yaz` 2026-12-14 cihazda geçti ([captures/wired-probe.txt](captures/wired-probe.txt)); `wired-write` açıldı.
- Tuş ataması (Ctrl+C, Win+E) 2026-12-14 kablosuzda fiziksel basışla doğrulandı.
- Gerçek hub ile pencere akışları (tepsi, profiller ve sabitleme, fare sayfası ve OSD, yedekten geri yükleme, açık/koyu tema) 2026-12-14 kullanıcı tarafından doğrulandı. Faz 3'ün elle doğrulamaları tamam.

**Faz 4 sonucu:** Pencereye "Ekran" sayfası eklendi: 128×128 tuvalde sürükle-bırak tasarım (pil yüzdesi/çubuğu, DPI, profil, tarih, metin, resim; arka plan rengi ya da kırpılabilir resim), 5 katmana gönderme, deneysel GIF, standdaki son görüntüler, saat eşitleme, isteğe bağlı otomatik pano. Yeni `apex-screen` crate'i pencere ile arka planın ortak çizicisi; `apex_proto::screen` paketleri kurar. Ekran içeriği flash'a yazıldığı için panoda saat parçacığı yok, otomatik güncelleme varsayılan kapalı (en az 30 dk, günde 24), 50 yazmadan sonra onay istenir. Ölçüm (release, 2026-12-14): arka plan boşta 1,6 MB özel çalışma kümesi, 60 sn'de 78 ms CPU; pencere 5,2 MB (Ekran sayfasında 26–29 MB özel, 41–49 MB çalışma kümesi); exe 9,9 MB. Plan: [2026-12-14-faz4-stand-ekrani.md](superpowers/plans/2026-12-14-faz4-stand-ekrani.md).
- Elle denemeler (2026-12-14, cihazda) geçti: saat, tek resim, fiş çekip takma, kopma, otomatik pano, dosya seçme/sürükleme, GIF. Standın tuşu GIF, resim ve saat ekranları arasında geçiyor.
- Elle denemede bulunan: ekran paketleri 1 ms arayla kayboluyor (görüntü parçalanıyor); paket arası 3 ms'ye çekildi (en küçük düzgün 2 ms). GIF yüklemesi 10 ms'de 315 sn sürüyordu; 3 ms ile süre kullanıcıca doğrulanacak.
- 2026-12-14 elle deneme: saat, tek resim, fiş, kopma, otomatik pano ve dosyalar geçti; ekran paketleri arası 3 ms (screen-tune: en küçük düzgün 2 ms); GIF 315 sn'den ~2 dk'ya indi ve düzgün oynuyor. Faz 4'ün elle denemeleri tamam.
- Açık: katman 1-5'in standda ne yaptığı bilinmiyor (tuş sırasında tek resim ekranı var).

**Faz 5 sonucu:** Sürüm paketi `tools/paket/paketle.ps1` ile üretilir (`dist/ApexPanel-0.1.0.zip`, ~5,3 MB): zip açılır, `kur.cmd` çalıştırılır; program `%LOCALAPPDATA%\Programs\ApexPanel` içine kurulur ve ilk kurulumda açılışta başlatma açılır, güncellemede kullanıcının seçimi korunur; `kaldir.cmd` ayarları ve yedeği bırakır. Açılışta başlatma ayar penceresinden ve tepsi menüsünden kapatılır (kapatınca eski yola ait Run kaydı da silinir; başka yerden çalıştırılan kopya çalışır durumdaki kaydı değiştirmez). Ölçüm (release, 2026-12-14): arka plan boşta 1,26 MB özel çalışma kümesi (13 MB çalışma kümesi), 60 sn'de 109 ms CPU; pencere 5,3 MB özel (22,5 MB çalışma kümesi), Ekran sayfasında 25,4 MB özel (42,9 MB çalışma kümesi); exe 9.841.664 bayt (~9,84 MB). Plan: [2026-12-14-faz5-son-rotus.md](superpowers/plans/2026-12-14-faz5-son-rotus.md).

**v0.2.0 (arayüz yenileme ve logo, 2026-12-14):** Ayar penceresi kenar çubuksuz, üstte sekmeli "Sade" düzene geçti (turuncu vurgu, Windows'un koyu/açık temasını izler); denetimler `ui/theme.slint` + `ui/widgets.slint` içinde kendi bileşenlerimiz, simgeler sistem fontundan. Logo `tools/logo/logo.py` ile üretilir, exe'ye `winresource` ile gömülür; tepsi pil yüzdesi bilinmiyorken logoyu gösterir. Ölçüm (release, kurulu kopya): arka plan boşta 1,72 MB özel çalışma kümesi (15,2 MB çalışma kümesi), 60 sn'de 109 ms CPU (aynı anda ölçülen v0.1.0: 1,66 MB; fark ölçüm gürültüsü düzeyinde); pencere 5,5 MB özel (24,1 MB çalışma kümesi), Ekran sayfasında 27,4 MB özel (46,5 MB çalışma kümesi); exe 9.868.800 bayt (v0.1.0'a göre +27 KB). Tasarım: [2026-12-14-arayuz-yenileme-design.md](superpowers/specs/2026-12-14-arayuz-yenileme-design.md).
- Boyut ölçütü yoktur (10 MB exe sınırı kaldırıldı); tek ölçüt çalışırken düşük RAM kullanımıdır.
- Exe boyutu: `toml` 1'e geçiş 46 KB kazandırdı; `opt-level` "s"/2 büyütüyor. Büyük kalan parça Slint'in zorunlu açtığı Çince/Japonca/Tayca sözlükleri (~3 MB). Yalnızca `i-slint-core` yamalanarak kapatılabilir (ölçülen: ~6,8 MB); her Slint güncellemesinde bakım istediği için uygulanmadı.
- Pencerede erişilebilirlik (accesskit) derlemede yok (Faz 3'ten beri); açmak exe'yi büyütür.

**v0.2.1 (2026-12-14):** Orijinal yazılım kapanınca açık kalan `iot_driver` süreci artık ayrı tanınıyor: pencere nedeni söylüyor, "Süreci kapat" düğmesi kapatıyor (kendiliğinden süreç sonlandırılmaz). Tepsiden Çıkış ayar penceresini de kapatıyor. "Kaydet ve uygula" kalktı; ayarlar 600 ms gecikmeyle kendiliğinden uygulanıyor, yalnız ekran ayarı için düğme kaldı (flash yıpranması). Ekran sayfası sadeleşti, "Ekranı temizle" eklendi (44, tüm içeriği siler; cihazda henüz doğrulanmadı: `apexprobe screen-erase --yaz`). Sürüm tek dosya: `ApexPanel-Kurulum.exe` (kurar; kaldırma Windows Uygulamalar listesinden).
- Elle denenecekler: ekran silme, "Süreci kapat", tepsiden Çıkış, anında uygulama, kaldırma.

**v0.2.2 (2026-12-14):** Ekran silme komutu 172'ye düzeltildi (stand `dangle` sınıfı) ve cihazda doğrulandı. Ekran sayfası adım adım düzene geçti: resim/GIF seç, önizle, gönder; canlı pano ayrı sekmede; katman seçimi gizli, GIF anahtarı kalktı.

**v0.2.3 (2026-12-14):** Ekran sayfası tek akış: resim/GIF seç, önizle, yuva (1-5, ilk boş seçili), gönder. Pil/DPI/tarih/metin öğeleri aynı sayfadaki "Özelleştir" bölümünden eklenir; ayrı pano sekmesi ve düzenleyici kalktı.
- Açık: standın tuşunun birden çok resim yuvasını gezip gezmediği cihazda doğrulanmadı (orijinal yazılımda gösterilecek yuvayı seçen komut yok).

**v0.2.4 (2026-12-14):** Ekran sayfasında her öğe en fazla bir kez eklenir; düğmeler aç-kapa. Profiller sayfası sadeleşti: solda profil seçimi (farede etkin olan işaretli), sağda "Ne zaman kullanılsın?" (oyunlar, varsayılan ve sabitle anahtarları). Oyun yalnızca program seçilerek eklenir.

**v0.2.5 (2026-12-14):** Fare, Tuşlar, Pil ve gösterge, Yedek ve hakkında sayfaları da aynı kart düzenine geçti (ortak bileşenler `ui/widgets.slint` içinde). "✕" düğmesi simge fontuna alındı (görünmüyordu); en küçük pencere genişliği 800 px.

Faz 2'den 4'e kadar olan fazların ayrıntılı planları, Faz 1'de doğrulanan protokole göre yazılır.
