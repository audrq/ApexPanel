# Arayüz yenileme ve logo (v0.2.0)

## Amaç
Ayar penceresi daha modern görünsün; uygulamanın bir logosu olsun.

## Seçilen yön: "Sade"
- Kenar çubuğu yok. Üstte marka adı + sağda bağlantı/pil rozeti, altında sekmeler (etkin sekmede 3 px vurgu çizgisi).
- Sayfa: 32 px yan boşluk, 26 px başlık, sağında profil seçici. Kart yerine ince ayırıcı çizgili ayar satırları
  (solda ad + kısa açıklama, sağda denetim).
- Altta şerit: "Geri al" + vurgulu "Kaydet ve uygula".
- Köşe yarıçapı 6 px. Yazı: Segoe UI Variable (sistem). Simge: Segoe Fluent Icons (sistem). Yeni font/görsel gömülmez.
- Tema Windows'un açık/koyu ayarını izler.

| Belirteç | Koyu | Açık |
|---|---|---|
| zemin | #1f1c1a | #fbf9f6 |
| üst/alt şerit | #191715 | #f3efea |
| yüzey | #262220 | #ffffff |
| alan | #2d2926 | #ffffff |
| çizgi | #3a3531 | #e4ddd5 |
| yazı | #f5efe9 | #231e1a |
| soluk yazı | #aea49a | #6b625a |
| vurgu | #ff8a4c | #c2500c |
| vurgu üstü | #2a1204 | #ffffff |
| seçili satır | #3a2a20 | #fbeadd |

## Logo
Grafit karo üzerinde yeşil "A" ve küçük ekran karesi. `tools/logo/logo.py` → `crates/apexpanel/assets/apexpanel.ico`.
Exe simgesi (kaynak), pencere simgesi ve Başlat menüsü kısayolu bunu kullanır.
Tepsi: pil yüzdesi biliniyorsa yüzde yazmaya devam eder; bilinmiyorsa logo görünür.

## Yaklaşımlar
Grafit (etiketli kenar çubuğu, kartlar), Kokpit (simge rayı, büyük DPI kutuları), Sade (sekmeler, düz liste).
Kullanıcı Sade'yi ve 2 numaralı logoyu seçti (2026-12-14).

## Sınırlar
Exe < 10 MB, pencere < 50 MB, arka plan boşta ~1,3 MB. Yazılım çizicisi: gölge, bulanıklık yok.
Davranış ve Rust geri çağrıları değişmez.
