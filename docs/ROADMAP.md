# ApexPanel yol haritası

Tasarım: [docs/superpowers/specs/2026-12-13-apexpanel-design.md](superpowers/specs/2026-12-13-apexpanel-design.md)
Her faz kendi sohbetinde yürür (`Faz N: <ad>`). Her fazın planı `docs/superpowers/plans/` altında olur.

| Faz | Ad | İçerik | Durum |
|---|---|---|---|
| 1 | Protokol ve çekirdek | Rust kurulumu, workspace, paket/sağlama/güvenlik katmanı, HID erişimi, `apexprobe` keşif aracı, yalnızca okuma ile protokol doğrulama, ayar yedeği | Tamamlandı (2026-12-13) |
| 2 | Arka plan parçası | Ayar yazma, tepsi simgesi, pil uyarısı, DPI göstergesi, oyuna göre profil, Windows açılışı, orijinal program algılama | Tamamlandı (2026-12-13) |
| 3 | Ayar penceresi | Slint arayüzü (`--ui`), boru ile arka plana bağlantı, DPI/tarama hızı/tuş/debounce/uyku/kaldırma mesafesi, profil ve oyun bağlama ekranları | Tamamlandı (2026-12-14) |
| 4 | Stand ekranı | Ortak çizim crate'i, resim/GIF yükleme, canlı pano ve sürükle-bırak düzenleyici, önizleme, saat eşitleme | Bekliyor |
| 5 | Son rötuş ve ölçüm | RAM/CPU/boyut ölçümleri, tüm dal incelemesi, sürüm paketi | Bekliyor |

**Faz 1 sonucu:** Röle akışı çözüldü (orijinal programın trafiği Frida ile kaydedildi). Pil F7 durumunun `[2]` baytından okunuyor, DPI bildirimi MI_01 COL04'te var. Ayrıntılar [protocol.md](protocol.md). Faz 2 planı bu bulgulara göre yazılır.

**Faz 2 sonucu:** `apexpanel.exe` arka plan parçası saf Win32 ile yazıldı, 4 iş parçacığı çalışıyor: hub, aygıt işçisi, DPI dinleyici, boru. Yazma yalnızca 5/83/84 komutlarına açık; her SET'ten önce orijinal sürücü taze denetlenir, ilk yazmadan önce yedek alınır, değişiklik yoksa SET gönderilmez, her yazma geri okumayla doğrulanır. Dahili profil yuvaları: varsayılan profil yuva 0, oyun profilleri yuva 1. Ölçüm (release, 2026-12-13): boşta özel çalışma kümesi 1,25 MB, CPU %0 (70 sn), exe ~670 KB; orijinal sürücü benzetimi 3,6 sn'de algılandı, kapanınca ~4,6 sn'de yeniden bağlandı. Faz 3 arayüzü `\\.\pipe\ApexPanel` (satır başına JSON; komutlar status, get_config, set_config, apply_profile, pin, read_mouse, restore_backup). Plan: [2026-12-13-faz2-arka-plan.md](superpowers/plans/2026-12-13-faz2-arka-plan.md).
- Faz 3'e kalanlar: kablolu farede yazma doğrulanmadı (kapalı), tuş matrisi yazma, keşif aracında yedek denetiminin sıkılaştırılması.

**Faz 3 sonucu:** `apexpanel.exe --ui` Slint (fluent, yazılım çizici) ayar penceresi; tepsi simgesine sol tık ya da menüdeki "Ayarlar…" açar, açıksa öne getirir. Pencere cihaza dokunmaz, `\\.\pipe\ApexPanel` üzerinden çalışır (yeni komut `read_keys`, durumda `last_error`). Sayfalar: Fare (DPI kademeleri, tarama hızı, debounce 2–10 ms, kaldırma mesafesi Düşük/Orta/Yüksek, açı yakalama, 2.4G uyku süresi), Tuşlar (6 tuş; fare tuşları, tekerlek, DPI işlevleri, klavye + değiştirici, medya ve Windows kısayolları; makro hariç; sol tık her zaman korunur), Profiller (oluştur, kopyala, yeniden adlandır, sil, varsayılan, sabitle, oyun exe bağları), Pil ve gösterge, Yedek ve hakkında (yedekten geri yükleme). Tuş matrisi protokolü (80/208) çözüldü ve cihazda doğrulandı; yazma geri okumalı, sol tık iki aşamalı korunur, her yuvanın özgün matrisi yedeğe eklenir. Kablolu ayar yazımı `wired-write` bayrağıyla (varsayılan kapalı), doğrulaması `apexprobe wired-check --yaz` ile yapılır; kabloluda tuş matrisi (80) yazılmaz. Ölçüm (release, 2026-12-14): arka plan boşta 1,55 MB özel çalışma kümesi, 60 sn'de 62 ms CPU; pencere açıkken 5,3–5,5 MB; exe ~9 MB; pencere kapanınca süreç hemen biter. Plan: [2026-12-13-faz3-ayar-penceresi.md](superpowers/plans/2026-12-13-faz3-ayar-penceresi.md).
- Kablolu farede `wired-check --yaz` 2026-12-14 cihazda geçti ([captures/wired-probe.txt](captures/wired-probe.txt)); `wired-write` açıldı.
- Tuş ataması (Ctrl+C, Win+E) 2026-12-14 kablosuzda fiziksel basışla doğrulandı.
- Gerçek hub ile pencere akışları (tepsi, profiller ve sabitleme, fare sayfası ve OSD, yedekten geri yükleme, açık/koyu tema) 2026-12-14 kullanıcı tarafından doğrulandı. Faz 3'ün elle doğrulamaları tamam.

Faz 2'den 4'e kadar olan fazların ayrıntılı planları, Faz 1'de doğrulanan protokole göre yazılır.
