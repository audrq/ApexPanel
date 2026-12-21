# Arayüzü sıfırdan tasarlama ve kurulum sihirbazı (v0.3) — Tasarım

Tarih: 2026-12-20 · Durum: kullanıcı maketi onayladı (2026-12-20)
Maket: [2026-12-20-arayuz-maket.html](2026-12-20-arayuz-maket.html) (tarayıcıda açılır; Ayar penceresi / Kurulum / Kaldırma, açık/koyu, 800×540 anahtarları)

## 0. Amaç, hedefler, kısıtlar

**Neden:** Kullanıcı: "bakışta güzel görünüyor ama bir düzen ve uyum içinde değil; özellikle Ekran penceresi hâlâ karmaşık." Kurulum tek bir "kurulsun mu?" kutusu; hızlı ama başkası ne kurduğunu anlamıyor. Amaç, programı tanımayan birinin de kurup rahatça kullanabilmesi.

**Hedefler**
- Ayar penceresi sıfırdan: sol menü, ilk sayfa "Genel bakış", tek yerleşim sistemi, sade Türkçe adlar ve tek satır açıklamalar.
- Ekran sayfası 3 adımlı tek akış; nadir/tehlikeli işler "Gelişmiş…" penceresinde.
- Aynı exe içinde kurulum ve kaldırma sihirbazı (Slint penceresi, yalnız kurarken/kaldırırken açılır).
- Hiçbir özellik kaybolmaz (yerleri §8'de).

**Hedef olmayanlar:** Arka plan hizmetinin (tepsi, hub, aygıt işçisi, OSD) davranışı ve protokol; yeni cihaz özellikleri; makro düzenleyici; kurulum klasörünü değiştirme.

**Karşı hedefler (çalışsa bile başarısızlık):**
- Arka plan hizmetinin RAM'inin artması (boşta ~1,3–1,7 MB özel çalışma kümesi korunur). Kullanıcının tek kesin şartı budur.
- Yazma güvenliği katmanlarının (yasak liste, sürücü denetimi, yedek, geri okuma) gevşemesi.
- Ekranın gereksiz flash yazmasına yol açan akış (gönderim yine yalnız açık düğmeyle).
- Pencerenin 800×540'ta taşması ya da gönder düğmesinin görünmez olması.

**Kısıtlar:** Slint 1.19, yazılım çizici (gölge, bulanıklık, degrade, kesik kenarlık yok); yalnız sistem fontları; pencere < 50 MB; boru protokolü (`ipc.rs`) gerekmedikçe değişmez, değişirse geriye uyumlu eklenir; 600 ms otomatik uygulama korunur.

## 0.1 Yaklaşımlar

| Yol | Ne | Artı / eksi |
|---|---|---|
| A) Mevcut sayfaları düzeltmek | Kart/boşluk tutarlılığı, Ekran'ı sadeleştirmek | Az iş; ama "uyum yok" sorunu iskeletten geliyor (üst sekme + alt şerit + her sayfanın kendi düzeni), kökten çözmez |
| **B) Yeni iskelet + ortak bileşen kütüphanesi, sayfalar baştan — seçildi** | Sol menü, tek sayfa iskeleti, `widgets.slint` yeniden; Rust tarafındaki sayfa mantığı (model.rs, bridge, client) korunur, bağlamalar yeni sayfalara taşınır | Uyumu garanti eder; Rust mantığı ve boru korunduğu için risk sınırlı |
| C) Başka UI çatısı (WinUI/web) | — | Elendi: RAM ve exe hedefleriyle çelişir, Slint zaten var |

Kullanıcı yönü ("sıfırdan, Gemini'yle birlikte, kullanım kolaylığı") ve bizim önerimizin harmanını onayladı. Taslak Sonnet ile çıkarıldı, Gemini Neon ikinci görüş verdi (§10), birleşik maket kullanıcıca onaylandı.

**Kullanıcının bilgisi dahilinde eklenen üç davranış:** kaldırmada "Ayarlarımı ve yedeği de sil" (varsayılan kapalı), Uygulama sayfasında "ApexPanel'i kaldır…", kurulumda masaüstü kısayolu (varsayılan kapalı).

---


## 1. Sorunun teşhisi

Mevcut pencerede uyumsuzluk kaynakları: (a) üstte sekmeler + altta ortak şerit + sayfa içinde başlık/profil seçici yer değiştiriyor; (b) her sayfa kendi kart düzenini kuruyor (Fare 2 sütun, Tuşlar tek sütun, Ekran 300 px sabit + kayan sütun); (c) denetimlerin yeri değişken (bazen etiketin altında, bazen sağda); (d) teknik terimler (debounce, kaldırma mesafesi, açı yakalama) açıklamasız; (e) Ekran sayfasında 6 ayrı kart, gizli bölüm ("Özelleştir"), iki farklı mod (resim/GIF) ve yıpranma uyarıları dağınık.

Çözüm ilkeleri: **tek ızgara, tek kart, tek satır kalıbı, tek yazı ölçeği**; her sayfada aynı iskelet (başlık → kartlar); ayar satırında etiket solda, denetim sağda; teknik terim yok ya da altında tek satır açıklama; nadir kullanılan şey "Gelişmiş"te.

## 2. Bilgi mimarisi (sol kenar çubuğu)

| # | Öğe | Simge (Segoe Fluent) | İçerik |
|---|---|---|---|
| 1 | **Genel bakış** | E80F | Pil, geçerli DPI + düzey seçimi, aktif profil + hızlı geçiş, bağlantı durumu |
| 2 | **Fare** | E962* | DPI düzeyleri, güncelleme hızı, tıklama gecikmesi, kaldırma yüksekliği, düz çizgi desteği, uyku |
| 3 | **Tuşlar** | E765 | 6 tuş ataması |
| 4 | **Profiller** | E77B | Profil seçimi/yönetimi, oyun bağlama, varsayılan, sabitleme |
| 5 | **Ekran** | E7F4 | Stand ekranı: 3 adımlı akış, Gelişmiş penceresi |
| – | ayırıcı çizgi | | |
| 6 | **Bildirimler** | E7ED* | Pil uyarısı, DPI göstergesi |
| 7 | **Uygulama** | E713 | Windows'la başlat, arka plan, yedek, hakkında, kaldır |

\* Kod noktaları uygulamada Windows 11'de gözle doğrulanacak (Fare/Bildirimler emin değilim); simge fontu eksikse metin yine anlaşılır, çünkü simge yalnız süs.

Kenar çubuğu altı: **bağlantı kutusu** (yeşil/gri nokta + "Bağlı" / "Bağlı değil" + "AJ159 APEX · Pil %80") ve "Sürüm 0.2.5". Böylece bağlantı durumu her sayfada görünür; üstteki rozet kalkar. Başlangıç sayfası: Genel bakış.

Eski → yeni sayfa eşlemesi: Fare→Fare; Tuşlar→Tuşlar; Profiller→Profiller; Ekran→Ekran; "Pil ve gösterge"→Bildirimler (ama "Windows açılınca başlat" buradan Uygulama'ya taşındı); "Yedek ve hakkında"→Uygulama.

## 3. Yerleşim sistemi

### 3.1 Pencere
- Tercih edilen 960×640, en küçük **800×540**. Başlık çubuğu Windows'un (sistem) çubuğu.
- Kenar çubuğu **200 px** sabit (800 px'de de simge+yazı; daralmaz). İçerik alanı = pencere − 200 → 800 px'de 600, 960 px'de 760.
- İçerik: sol/sağ iç boşluk **24 px**, üst **20 px**, sayfa **en çok 760 px** genişlik, sola yaslı (ortalanmaz; kenar çubuğuyla hizalı kalır). Altta **32 px durum satırı** (tam genişlik şerit yok): sağda "✓ Uygulandı · 14:32" / "Uygulanıyor…" / hata metni (+ yalnız hata ya da kaydedilmemişte "Geri al / Kaydet").
- Üst bant bölgesi (içerik başlığının üstünde, tam genişlik): ① orijinal sürücü/`iot_driver` uyarısı (sarımsı `warnbg`, "Süreci kapat" düğmesi), ② bilgi/hata çubuğu ("Kapat"). Yalnız gerekince görünür; her ikisi aynı bileşen, 40 px.

### 3.2 Boşluk ölçeği (4 pt tabanlı; yalnız bunlar kullanılır)
`4 · 8 · 12 · 16 · 24 · 32`
- 4: simge–yazı küçük aralık; 8: bir gruptaki denetimler arası; 12: kartlar arası (dikey ve yatay); 16: kart iç yan boşluğu, satırdaki etiket–denetim arası; 24: sayfa kenar boşluğu; 32: büyük bölüm ayırma (yalnız kurulum sihirbazında).

### 3.3 Yazı ölçeği (Segoe UI Variable)
| Rol | Boyut/satır | Ağırlık | Kullanım |
|---|---|---|---|
| Sayfa başlığı | 22/28 | 600 (Display) | Her sayfada bir kez |
| Büyük sayı | 32/36 | 600 (Display) | Pil %, DPI (yalnız Genel bakış) |
| Kart başlığı | 15/20 | 600 (Display) | Kart ve adım başlığı |
| Gövde | 13/18 | 400 (Text) | Etiket, denetim yazısı |
| Gövde vurgulu | 13/18 | 600 | Seçili öğe, tuş adı |
| Yardımcı | 12/16 | 400, `muted` | Tek satırlık açıklama, durum |
En küçük yazı 12 px; tek istisna stand yuvası küçük resim altı etiketi (11 px yerine 12 px sığmazsa).

### 3.4 Renk belirteçleri
Sıcak nötr + turuncu vurgu korunuyor (mevcut `Theme` ile uyumlu; yeni olanlar **kalın**).
| Belirteç | Açık | Koyu | Kullanım |
|---|---|---|---|
| `bg` | #faf8f5 | #1f1c1a | İçerik zemini |
| **`side`** | #f2eee9 | #181614 | Kenar çubuğu, kurulum sol paneli/alt çubuğu |
| `surface` | #ffffff | #272321 | Kart |
| `field` | #ffffff | #2f2b28 | Giriş/düğme/seçici zemini |
| `line` | #e6dfd7 | #37322e | Kart kenarı, satır ayırıcı |
| **`line2`** | #d3c9be | #4a443f | Denetim kenarı (düğme, giriş, anahtar) |
| `fg` | #231e1a | #f5efe9 | Yazı |
| `muted` | #6b625a | #aea49a | Yardımcı yazı |
| `accent` | #c2500c | #ff8a4c | Vurgu, birincil düğme, seçili çizgi |
| `on-accent` | #ffffff | #2a1204 | Vurgu üstü yazı |
| `selected` | #fbeadd | #3a2a20 | Seçili satır/öğe zemini |
| `hover` | #0000000a | #ffffff14 | Üzerine gelince |
| `danger` | #c0362c | #ff6b60 | Silme, hata |
| **`danger-bg`** | #fbe9e6 | #3d2321 | Hata bandı |
| **`ok`** | #2e8b57 | #4cc38a | Bağlı, başarı (açık temada eskiden #3fbf6f düşük kontrastlıydı) |
| **`ok-bg`** | #e5f4ea | #1f3328 | |
| **`warn` / `warn-bg`** | #8a5a00 / #fdf1dc | #f2b45a / #3a2f1a | Uyarı bandı, yıpranma notu |
| **`track`** | #e1d9cf | #3d3733 | Kaydırıcı/ilerleme/anahtar kapalı zemini |
Kontrast: `fg`/`surface` ≥ 14:1; `muted`/`surface` ≥ 5,5:1; `on-accent`/`accent` ≥ 4,8:1 (açık), 6:1 (koyu). Odak: 2 px `accent` dış çizgi (mevcut davranış korunur). Açık/koyu Windows'u izler.

### 3.5 Bileşen kuralları
- **Kart:** `surface` dolgu, 1 px `line`, **köşe 8**, iç yan boşluk 16. Başlık satırı 48 px (varsa), başlığın altında 1 px `line` ayırıcı. Kartlar arası 12.
- **Ayar satırı (en çok kullanılan kalıp):** min yükseklik **52**, dikey iç 10, üstte 1 px `line` (ilk satır dahil kart başlığından ayırır). Solda etiket (13) + altında tek satır açıklama (12, `muted`) — **etiket sütunu esner**; sağda denetim, **sağa hizalı**, `flex:none`. Anahtar (toggle) her zaman satırın en sağ ucunda. Satır içinde denetim hiçbir zaman etiketin altına inmez.
- **Denetim yükseklikleri:** düğme/seçici/sayı girişi **32**; büyük birincil düğme **40** (yalnız "Standa gönder", "Kur"); anahtar 40×22; kaydırıcı çubuğu 4, topuz 16 (yuvarlak, düz); kısa segmentli seçici 30.
- **Köşe:** denetim 6, kart 8, hap/rozet 11 (yükseklik/2), hap profil çipi 18.
- **Düğme türleri:** birincil (dolgu `accent`), ikincil (`field` + `line2`), düz (yalnız `accent` yazı), tehlikeli (kenar/yazı `danger`; onay penceresinde dolgulu). Bir görünümde en çok bir birincil düğme.
- **Seçili öğe:** `selected` dolgu + metin 600; kenar çubuğunda ayrıca solda 3 px `accent` çubuk; çiplerde 1 px `accent` kenar.
- **Sayfa başlığı bandı:** min 56; solda başlık + 1 satır açıklama; **sağda eylem alanı** (Fare/Tuşlar'da "Düzenlenen profil" seçici; Profiller'de "+ Yeni profil"; Ekran'da stand rozeti + "Gelişmiş…"). Başlığın altı 16.
- **Sütun kuralı:** Tek sütun (kartlar alt alta, tam genişlik) varsayılan. İki sütun yalnız (1) Genel bakış'ta 2×2 eşit kutu, (2) Ekran'da sol önizleme + sağ adımlar. Başka düzen yok.
- **Boş/yükleniyor:** "Ayarlar henüz yüklenmedi. Arka plan çalışıyorsa birkaç saniye içinde yüklenir." — sayfanın başında tek yardımcı metin (şimdiki gibi); denetimler `enabled: false`.
- **Onay pencereleri:** sayfanın üstünde `#000000a0` örtü + 420 px kart (iç 20), başlık 17 px, düğmeler sağda: ikincil "Vazgeç" + birincil/tehlikeli.

## 4. Sayfa sayfa yerleşim

### 4.1 Genel bakış
Başlık: "Genel bakış" / alt: "AJ159 APEX bağlı ve hazır." (bağlı değilse: "Fare bulunamadı. Alıcının takılı olduğundan emin olun."). Eylem alanı boş. İçerik 2×2 eşit kutu (kart iç 16, aralık 12; 960'ta her biri ~374 px, 800'de ~270 px):
1. **Pil** — başlık + sağda "Kablosuz · 2.4G"; büyük "%80" + "şarj var"; 8 px ilerleme çubuğu (yeşil; ≤%20 `warn`, ≤%10 `danger`); altta "%20 ve %10'da uyarı verilir. Değiştir" (→ Bildirimler).
2. **Hassasiyet** — büyük "1600 DPI"; altında 4 sütunlu ızgarada düzey düğmeleri (48 px; "Düzey 3 / 1600"); tıklayınca o düzey etkin olur (mevcut `stage-activated`). Seçili: `selected` + `accent` kenar. 8 düzeye kadar 2 satır.
3. **Profil** — satır listesi (36 px): radyo + ad + rozet ("Varsayılan", "● Şu an farede"); tıklayınca profil fareye **hemen** uygulanır (`apply_profile`). Altında satır: "Bu profile sabitle" anahtarı (`pin`).
4. **Bağlantı** — 40 px durum satırları: Fare (Bağlı · 2.4G), Stand ekranı (+ "Ekranı değiştir →"), Arka plan (Çalışıyor), Orijinal Ajazz programı (Kapalı / **Çalışıyor** → kırmızı nokta + uyarı bandı).
Profil listesi **en çok 5 satırdır** (satır 32 px); altında "Tüm profiller (N) →" bağlantısı Profiller sayfasına gider. **Bağlı değilken yalnız canlı eylemler pasif olur** (DPI düzey düğmeleri, profil hızlı geçişi, "Fareye uygula", "Fareden yeniden oku", "Standa gönder"; soluk + tıklanamaz). Ayarlar yine düzenlenir ve kaydedilir; durum satırı "Bağlı değil · değişiklikler kaydedilir, fare bağlanınca uygulanır" der. Pil "—".

### 4.2 Fare
Başlık: "Fare" / "Hassasiyet ve tepki ayarları. Değişiklikler kendiliğinden uygulanır." Eylem: **"Düzenlenen profil" + seçici** (180 px).
- **Kart "Hassasiyet (DPI)"** (sağ başlıkta "En fazla 8 düzey · işaretli olan şu an kullanılır"). Her düzey 44 px satır: radyo (18 px, etkin düzey) · "Düzey N" (64 px) · kaydırıcı (esner) · sayı kutusu (76 px, 50–42000 adım 50) · çöp simgesi (32). Etkin satır `selected` zeminli. Altta 40 px "+ Düzey ekle" (kesik çizgi yok: 1 px düz `line` kenar + `bg` dolgu; 8'de gizli). **Kaydırıcı parçalı ölçeklidir:** çubuğun ilk yarısı 50–3200 (adım 50), ikinci yarısı 3200–42000 (adım 50'ye yuvarlanır); böylece her aralığa kaydırıcıyla ulaşılır, sayı kutusu kesin değer içindir.
- **Kart "Tepki"** (5 standart ayar satırı):
  1. Güncelleme hızı (Hz) — segmentli, kısaltılmış etiketler: 125 · 250 · 500 · 1k · 2k · 4k · 8k (7 parça; 800 px'te sığar).
  2. Tıklama gecikmesi — kaydırıcı 2–10 + "4 ms".
  3. Kaldırma yüksekliği — segmentli Düşük/Orta/Yüksek.
  4. Düz çizgi desteği — anahtar.
  5. Boşta uyku süresi (2.4G) — anahtar; açılınca solunda sayı kutusu + "sn · 0 = hiç uyuma"; kapalıyken açıklama "Fare kendi değerini kullanır."
- Sayfa sonu: düz düğme "Ayarları fareden yeniden oku".
Kaldırılan: sayfa içi "Profil:" etiketi satırı (başlık bandına taşındı), "Vurgulu kademe etkin olan." ipucu (radyo + başlık açıklaması yetiyor).

### 4.3 Tuşlar
Başlık: "Tuşlar" / "Farenin 6 tuşuna ne yapacağını söyleyin." Eylem: profil seçici.
- **Kart A**: tek satır — "Bu profilde tuşları değiştir" + anahtar (açıklama: "Kapalıyken farenin kendi tuş ayarlarına dokunulmaz."). Kapalıyken Kart B gizli.
- **Kart B "Tuş atamaları"** (başlık sağında kilit simgeli "En az bir tuş Sol tık olarak kalmalı"): 3 sütunlu ızgara, sütun başlıkları **"Tuş | İşlev | Seçenek"**. Sütun genişlikleri 130 / 140 / esner. Satır 52 px: tuş adı (600; "Orta tuş" altında "tekerlek tıkı") · işlev seçici (Devre dışı, Fare tuşu, Tekerlek, DPI, Klavye, Medya ve Windows) · seçenek seçici. "Klavye" seçilince üçüncü hücre: değiştirici seçici (76 px) + "+" + yakalanan tuş kutusu. **Yakalama ipucu düğmenin içindedir:** tıklayınca kutu vurgulanır ve yazısı "Tuşa basın… (Esc iptal)" olur (ayrı yardımcı metin yok); ikinci tuş için "+ ikinci tuş" bağlantısı (mevcut davranış). Uyarı metni (`warn-text`) kartın üstünde kırmızı `ErrorText`.
- Sayfa sonu: düz düğme "Tuşları fareden yeniden oku".
Adlar: "Sol tuş", "Sağ tuş", "Orta tuş", "İleri yan tuş", "Geri yan tuş", "DPI tuşu".

### 4.4 Profiller
Başlık: "Profiller" / "Her oyun için ayrı fare ayarı kullanın; oyun açılınca kendiliğinden geçilir." Eylem: birincil **"+ Yeni profil"** (ad girme penceresi, mevcut dialog-mode).
- **Profil çipleri** (kartın dışında, tek satır, sarar): 36 px hap; seçili `selected`+kenar; farede etkin olanın solunda yeşil nokta. Eski "1 · Profil seç" kartı gider.
- **Kart "profil ayrıntısı"** (iç 16): üst satır: ad (17/24, 600) + "Şu an farede kullanılıyor" yardımcı; sağda üç düğme "Adını değiştir | Kopyala | **Sil** (tehlikeli)". Altında: "DPI için Fare, tuşlar için Tuşlar sayfasını kullanın." (bağlantılar o sayfaya gider).
- **Kart "Ne zaman kullanılsın?"**: "Bu programlardan biri açılınca bu profile geçilir:" → exe satırları (40 px: simge + ad + ✕); "+ Program ekle…" (dosya seçici). Sonra 2 ayar satırı: "Hiçbir oyun açık değilken bu profil kullanılsın" (varsayılan; açıklama "Şu an varsayılan profil: X") ve "Her zaman bu profili kullan" (sabitle; "Açıkken oyunlara bakılmaz, hemen uygulanır.").
- **Gelişmiş** (kapalı açılır kart): "Oyun açılıp kapanınca geçiş gecikmesi" 1000 ms (eski "ms sonra değişir" cümlesi).
- **"Fareye uygula"** ikincil düğmesi detay kartının üst satırında geri geldi (sağda). Profil zaten farede etkinse düğme yerine yeşil rozet "● Farede etkin" görünür. Fare/Tuşlar'da düzenlenen profil farede etkin olandan farklıysa başlığın altında **ince şerit** (32 px, `selected` zemin) görünür: "Yalnız 'Ofis' profiline kaydedilir. · [Etkinleştir]". Etkin olanda şerit yoktur.

### 4.5 Ekran — yeni akış (ayrıntı §5)
Başlık: "Ekran" / "Şarj standının 128×128 ekranına resim ya da GIF gönderin." Eylem: durum rozeti ("● Stand bağlı" yeşil / "● Stand bağlı değil" gri) + ikincil düğme **"Gelişmiş…"** (pencere açar).
Gövde: **sol sütun** (sabit, kaymaz) canlı önizleme; **sağ sütun** 3 numaralı adım kartı.

### 4.6 Bildirimler
Başlık: "Bildirimler" / "Pil uyarıları ve DPI değişince ekranda çıkan gösterge." Tek sütun, 2 kart:
- **Pil uyarısı**: "Pil azalınca bildir" (anahtar; "Şarj aşağıdaki seviyelere düşünce Windows bildirimi gelir."). Açıkken **tek blok** satır: "Uyarı seviyeleri" (açıklama "Şarj bu seviyelere düşünce uyarılır. En fazla 4 seviye.") ve altında tek sırada çipler "%20 ✕", "%10 ✕" + sağda sayı kutusu (64 px) · "%" · "Ekle". Ayrı "Seviye ekle" satırı yok.
- **DPI göstergesi**: "DPI değişince ekranda göster" (anahtar; "Hassasiyet düzeyi değişince ekranda kısa süre DPI değeri görünür."). Açıkken: "Ne kadar kalsın?" (500–5000 ms, sayı kutusu "1500 ms"), "Nerede görünsün?" (segmentli Alt orta | Üst orta | Orta).

### 4.7 Uygulama
Başlık: "Uygulama" / "Başlatma, yedek ve program bilgileri." 3 kart:
- **Başlatma**: "Windows açılınca başlat" (anahtar); "Arka plan hizmeti" (rozet "● Çalışıyor" + "Başlat" düğmesi çalışmıyorsa etkin).
- **Yedek**: "Son yedek: 14 Ara 2026, 21:07" + açıklama; "Yedekten geri yükle…" (onay penceresi: "Farenin ayarları ve tuşları yedekteki hâline döner. Bu işlem bir dakika kadar sürebilir."; geri yükleme sürerken düğme "Geri yükleniyor…").
- **Hakkında**: "ApexPanel 0.2.5 — AJ159 APEX için hafif, resmî olmayan ayar programı. Ajazz ile bağlantılı değildir." + satır "ApexPanel'i kaldır" ("Ayarlarınız ve yedek silinmez.") → tehlikeli düğme "Kaldır…" kaldırma sihirbazını açar (yeni; Windows Uygulamalar listesi yine çalışır).

## 5. Ekran sayfası: adım adım akış

Hedef: ilk kez gören biri 3 hareketle ekrana resim yollar; gerisi gizli.

**Düzen (800×540'ta da çalışır).** Sayfa kaymaz. Sol: önizleme (kaymaz). Sağ: 1. ve 2. adım kaydırılabilir alanda. **Altta tam genişlikte sabit "gönder çubuğu"** (3. adımın kendisi): yalnız yuva seçici + "Standa gönder" düğmesi + bir durum satırı pinlenir; 3. adım için ayrı kart/başlık yoktur. **Adım numarası başlık satırının içinde** (26 px daire + başlık yan yana; sol içerik girintisi yok). Önizleme boyutu: 960×640'ta 256 px (2×), 800 genişlikte 192 px (1,5×), 540 yükseklikte 160 px (1,25×) + 8–12 px siyah çerçeve. Resim seçilince altına "Doldur | Tamamı" segmentli seçici (ipucu: "Resim ekranı doldurur, taşan kısım kırpılır" / "Resmin tamamı görünür"). 540 px yükseklikte önizleme altındaki yardımcı yazı gizlenir.

1. **Adım 1 — Resim ya da GIF seç** (başlangıçta vurgulu, numara dairesi `accent` kenarlı). 64 px **tıklanabilir kart** (kesik çizgi yok; 1 px düz `line` kenar + `bg` dolgu; solda simge, "**Bilgisayardan resim/GIF seç**", altında "ya da dosyayı bu pencereye sürükleyip bırakın · PNG, JPG, BMP, GIF"). Pencereye dosya sürükleyip bırakma zaten uygulamada var (`ui/screen_page.rs`) ve korunur; kart aynı zamanda düğmedir (klavye: Enter/Boşluk). Seçilince kart 48 px'lik dosya satırına döner: dosya adı + "1920×1080 · ortadan kırpıldı" + "Değiştir"; numara yeşil ✓ olur. GIF seçilirse alt satırda "GIF · gönderimi yaklaşık 2 dakika sürer", 2. adım pasif ("GIF'e bilgi eklenmez.") ve yuva seçici yerine "GIF'in tek bir ekranı var; öncekinin yerine geçer." gösterilir (mevcut `show-gif` mantığı).
2. **Adım 2 — Üstüne bilgi ekle** (*İsteğe bağlı*; resim seçilene kadar soluk). Altı çip: Pil %, Pil çubuğu, DPI, Profil, Tarih, Yazı (her biri en çok bir kez). **Davranış:** eklenmemiş çipe tıklamak öğeyi ekler ve seçer; **eklenmiş çipe tıklamak öğeyi SEÇER** (düzenlemek için; kapatmaz). Kaldırma: çipin üzerindeki **✕** ya da düzenleme kutusundaki "Kaldır". Seçili çip dolgulu `accent`, eklenmiş-seçilmemiş çip `selected`. Seçili öğe önizlemede mavi çerçevelidir; **fareyle sürüklenir, ok tuşlarıyla 1 px oynatılır, hızlı hizala düğmeleriyle** (↖ ↗ ↙ ↘ ✛: dört köşe + ortala, 4 px kenar payı) yerleştirilir. Düzenleme kutusu (yalnız bir öğe varken) iki satır: (1) "Seçili öğe · ad · Boyut [16] · 7 renk karesi", (2) "Konum · hizala düğmeleri · ipucu · Kaldır". **"Yazı" seçiliyken üçüncü satırda tam genişlikte metin kutusu** açılır. Seçim yapılınca düzenleme kutusu kaydırma alanında görünür kalır. **Kalktı:** "Özelleştir" açılır başlığı, "Saat eklenmez…" uzun notu, "Kendiliğinden güncelle" anahtarı (Gelişmiş'e).
3. **Adım 3 — Gönder çubuğu** (altta sabit, tam genişlik, 1 kart; içinde iki satır). Üst satır tek durum satırıdır (12 px): varsayılan ⚠ "Yuva 2'deki resmin üzerine yazılır. Stand belleği sınırlı yazıma dayanır; sık göndermeyin." (yuva boşsa "Yuva 3 boş. …"); resim yoksa "Önce bir resim seçin."; stand yoksa "Stand bağlı değil; bağlanınca gönderebilirsiniz."; gönderirken aynı yerde ilerleme çubuğu + "Yükleniyor… %42" (çubuğun dolgusunun kendi köşe yarıçapı vardır); bitince yeşil "✓ Gönderildi. Standın tuşuyla resim ekranına geçin." Alt satır: numara dairesi **3** · "Yuva" · **40 px** küçük resimler yuva 1–5 (800 px'te 5'i sığar; dolu: son gönderilenin resmi; boş: "boş"; seçili: 2 px `accent` kenar; küçük resimlerin köşeleri **keskin**, yuvarlak kap içinde kırpılmaz) · sağda büyük birincil **"Standa gönder"** (40 px; resim/stand yoksa devre dışı). Gönderirken düğme "Gönderiliyor…". Çok yazma onayı (50 yazma) durum satırında "Yine de gönder | Vazgeç" olarak kalır.
4. **"Gelişmiş…" penceresi** (üst başlıktaki düğme; 560 px; "Çoğu kullanıcının buna ihtiyacı olmaz."): (a) "Standın saatini bilgisayarla eşitle" + "Şimdi eşitle" + anahtar; (b) "Resmi kendiliğinden güncelle" anahtarı — açıklama "Pil/DPI gibi öğeler değiştikçe resim yeniden gönderilir. En sık 30 dakikada bir; belleği yıpratır, gerekmedikçe açmayın." (en az 30 dk, günde 24 sınırı korunur); (c) "Standdaki her şeyi sil" + tehlikeli "Sil…" → mevcut onay penceresi ("TÜM resimler ve GIF'ler… 55 saniye… geri alınamaz"). "Tamam" ile kapanır.

Sonuç: ekranda aynı anda görünen kart sayısı 6 → 2–3; gizli bölüm yok; yıpranma uyarısı tek yerde (adım 3) + Gelişmiş'te ilgili anahtarın altında.

## 6. Kurulum sihirbazı (aynı exe, yalnız kurarken açılan Slint penceresi)

Kurulum yalnızca `ApexPanel-Kurulum.exe` adıyla ya da `--kur` ile; kaldırma `--kaldir` ile açılır (mevcut kural). Pencere **660×480**, boyutlandırılamaz, simge: mevcut logo. Sistem başlık çubuğu "ApexPanel Kurulumu". İki bölme: **sol panel 200 px** (`side` zemin, 1 px `line` sağda): 64 px logo, "ApexPanel" (17/22, 600), "Sürüm 0.2.5", altında 4 adımlık dikey liste (yuvarlak 22 px numara; geçmiş: yeşil ✓; şimdiki: `accent` kenar + 600; gelecek: `muted`). **Sağ bölme:** gövde (iç 32 yan, 28 üst, başlık 22 px) + **alt çubuk 56 px** (`side` zemin, üstte 1 px `line`): solda düz "İptal", sağda ikincil "Geri" + birincil ana düğme. İlerleme sırasında düğmeler devre dışı. Tüm metin Slint yazılım çiziciyle çizilen düz öğelerdir (resim yok).

### Ekran 1 — Hoş geldiniz
- Başlık: **ApexPanel'e hoş geldiniz**
- Metin: "Ajazz AJ159 APEX fare ve ekranlı şarj standı için hafif, resmî olmayan bir ayar programı. Orijinal Ajazz programının yerini alır ve arka planda yaklaşık 1,5 MB bellek kullanır."
- Madde işaretleri (simge + metin): "Hassasiyet (DPI), tuşlar ve profiller" · "Oyun açılınca profilin kendiliğinden değişmesi" · "Stand ekranına resim ve GIF gönderme" · "Pil uyarısı ve DPI göstergesi"
- Uyarı kutusu (`warn-bg`): "Orijinal Ajazz programı açıkken ApexPanel fareye yazmaz; ikisini aynı anda kullanmayın."
- **Canlı uyarı:** Orijinal Ajazz programı ya da `iot_driver` çalışıyorsa bunun üstünde ek uyarı kutusu çıkar: "Orijinal Ajazz programı (iot_driver) şu an çalışıyor. Kurulumdan önce kapatmanız önerilir." + **[Programı kapat]** düğmesi (ayar penceresindeki "Süreci kapat" ile aynı iş; kapanınca kutu kaybolur, kendiliğinden sonlandırma yok).
- Düğmeler: [İptal] ........ [İleri]
- *Güncelleme varsa* (kurulu sürüm bulunursa): başlık "ApexPanel'i güncelle", metin "Sürüm X'ten Y'ye güncellenecek. Ayarlarınız korunur."; ana düğme "İleri"; 2. ekranda "Windows açılınca başlat" gibi seçenekler **mevcut seçime** göre gelir (mevcut davranış: güncellemede kullanıcının seçimi korunur).

### Ekran 2 — Kurulum seçenekleri
- Başlık: **Kurulum seçenekleri**; alt: "Yönetici izni gerekmez; yalnızca bu Windows kullanıcısı için kurulur."
- "Kurulum klasörü" etiketi + salt okunur yol kutusu (36 px, tek satır, ortası/sonu "…" ile kırpılır): `C:\Users\<kullanıcı>\AppData\Local\Programs\ApexPanel` (ilk sürümde klasör değiştirilmez; bu bilinçli sadelik).
- Anahtarlı seçenekler (her biri satır):
  - **Windows açılınca başlat** — "Pil uyarısı ve profil geçişi için önerilir." (varsayılan açık; güncellemede mevcut ayar)
  - **Başlat menüsüne kısayol ekle** (varsayılan açık)
  - **Masaüstüne kısayol ekle** (varsayılan kapalı)
- Dipnot: "Gereken alan: yaklaşık 10 MB. Çalışan bir ApexPanel varsa kurulum onu kapatır."
- Düğmeler: [İptal] ........ [Geri] [**Kur**]

### Ekran 3 — Kuruluyor…
- Başlık: **Kuruluyor…**; "Lütfen bekleyin, birkaç saniye sürer."
- **Tek** 8 px ilerleme çubuğu + altında tek satır "geçerli adım" yazısı (solda) ve "%42" (sağda). Geçerli adım yazısı sırayla: "Çalışan ApexPanel kapatılıyor…" → "Dosyalar kopyalanıyor…" → "Kısayollar oluşturuluyor…" → "Windows Uygulamalar listesine kaydediliyor…". (Kurulum 1–2 sn sürdüğü için görev listesi yok; dönen halka yok — Slint'te kısmi kenarlık çizilemez.)
- Düğmeler: yalnız devre dışı "Kuruluyor…".

### Ekran 4 — Bitti
- Yeşil 56 px daire + ✓; başlık: **Kurulum tamamlandı**
- Metin: "ApexPanel saatin yanındaki tepsi simgesinde çalışıyor. Ayarları açmak için simgeye tıklayın." Yardımcı: "Simge görünmüyorsa görev çubuğundaki ^ okunun altına bakın."
- Ayar satırı (kutucuk yok; sihirbazın her yerinde ayar penceresindeki gibi **sağa hizalı anahtar**): "ApexPanel ayarlarını şimdi aç" [anahtar, varsayılan açık]
- Düğme: [**Bitir**] (işaretliyse arka planı ve `--ui` penceresini başlatır; mevcut davranış)

### Hata ekranı (4'ün yerine)
Kırmızı 56 px daire + ✕; **Kurulum tamamlanamadı**; "Program kopyalanamadı: dosya başka bir program tarafından kullanılıyor (hata 32)." (mevcut hata iletisi `{e}` olarak gelir); yardımcı: "ApexPanel'i tepsiden kapatıp yeniden deneyin. Hiçbir ayarınız değişmedi."; düğmeler [Kapat] … [**Yeniden dene**].

### Kaldırma sihirbazı (aynı görsel dil; sol panelde 3 adım: Onay · Kaldırma · Bitti)
1. **ApexPanel kaldırılsın mı?** — "Program, kısayollar ve Windows açılışında başlatma kaydı silinir. Çalışan ApexPanel varsa kapatılır." Bilgi kutusu (yeşil): "Ayarlarınız ve fare yedeği silinmez; yeniden kurarsanız olduğu gibi geri gelir." Ayar satırı + sağda anahtar (varsayılan **kapalı**): "Ayarlarımı ve yedeği de sil — %APPDATA%\ApexPanel klasörü kaldırılır. Geri alınamaz." *(Yeni seçenek; istenmezse kaldırılır, varsayılan davranış değişmez.)* **Anahtar açılınca bilgi kutusu uyarı rengine (`warn-bg`) döner ve metni "Ayarlarınız ve fare yedeği de silinecek. Bu işlem geri alınamaz." olur;** son sayfadaki metin de seçime uyar ("Ayarlarınız ve fare yedeği de silindi." / "Ayar klasörünüz silinmedi: %APPDATA%\ApexPanel"). **Sihirbaz Uygulama > "ApexPanel'i kaldır…" düğmesinden açıldıysa** onay sayfasında ek satır: "Ayar penceresinden başlattığınız için kaldırma sırasında ayar penceresi kapanır." Düğmeler [Vazgeç] … [**Kaldır** (tehlikeli dolgu)].
2. **Kaldırılıyor…** — tek ilerleme çubuğu + geçerli adım satırı: "Çalışan ApexPanel kapatılıyor…" · "Kısayollar ve başlatma kaydı siliniyor…" · "Program dosyaları kaldırılıyor…".
3. **ApexPanel kaldırıldı** — "Ayar klasörünüz silinmedi: %APPDATA%\ApexPanel" (silindiyse: "Ayarlarınız da silindi.") · "Fare, orijinal Ajazz programıyla yine kullanılabilir." [**Kapat**]

Uygulama notu (davranış değişmez): `install.rs` içindeki tek MessageBox yerine bu Slint penceresi; kurulum işi ayrı iş parçacığında çalışır, ilerleme sihirbaza kanalla bildirilir; masaüstü kısayolu ve "aç" seçimi yeni; diğer adımlar mevcut `install()` sırasını izler. Sihirbaz penceresi yalnız kurulum/kaldırma sürecinde açılır, bitince süreç sonlanır; arka plan (tepsi) süreci hiç değişmez. Bu pencerede resim yoktur (logo yalnız ikon dosyasından çizilen tek `Image`), böylece bellek ayar penceresinin altında kalır.

## 7. Adlandırma sözlüğü (eski → yeni, yardımcı metin)

| Eski | Yeni etiket | Yardımcı metin (12 px, tek satır) |
|---|---|---|
| Kademe / DPI kademeleri | **Düzey** / Hassasiyet (DPI) | "Fare üzerindeki DPI tuşuyla geçtiğiniz düzeyler. En fazla 8." |
| Vurgulu kademe etkin olan | (radyo işareti) | "işaretli olan şu an kullanılır" |
| Tarama hızı (Hz) | **Güncelleme hızı (Hz)** | "Farenin konumu saniyede kaç kez bildirilir. Yüksek = daha akıcı, pil daha çabuk biter." |
| Tuş gecikmesi / debounce | **Tıklama gecikmesi** | "Çift tıklama sorunu olursa artırın. Düşük = daha hızlı tepki." |
| Kaldırma mesafesi (lift-off) | **Kaldırma yüksekliği** | "Fare havaya kalkınca imlecin kaç mm'de durduğu. Düşük önerilir." |
| Açı yakalama (angle snap) | **Düz çizgi desteği** | "Hafif eğri hareketleri düzeltir. Oyunlarda kapalı tutun." |
| Uyku süresini ayarla | **Boşta uyku süresi (2.4G)** | "Fare kendi değerini kullanır." / "sn · 0 = hiç uyuma" |
| Fareden oku | **Ayarları fareden yeniden oku** | — |
| Profil: (seçici) | **Düzenlenen profil** | — |
| Bu profilde tuşları değiştir | aynı | "Kapalıyken farenin kendi tuş ayarlarına dokunulmaz." |
| Tür / alt tür | **İşlev / Seçenek** | — |
| Fare tuşu / Tekerlek / DPI / Klavye / Medya ve Windows | aynı | — |
| Sabitle (pin) | **Her zaman bu profili kullan** | "Açıkken oyunlara bakılmaz, hemen uygulanır." |
| Varsayılan | **Hiçbir bağlı program açık değilken varsayılan olsun** | "Şu an varsayılan profil: X" |
| Oyun ekle… | **Program ekle…** | "Bu programlardan biri açılınca bu profile geçilir:" |
| ms sonra değişir / Oyun değişince profil | **Geçiş gecikmesi** (Gelişmiş) | "Oyun penceresi kısa süre kapanıp açılırsa gereksiz geçiş olmasın." |
| OSD / DPI göstergesi | **DPI göstergesi** | "Hassasiyet düzeyi değişince ekranda kısa süre DPI değeri görünür." |
| Süre / Konum | **Ne kadar kalsın? / Nerede görünsün?** | — |
| Pil eşikleri | **Uyarı seviyeleri** | "En fazla 4 seviye." |
| Yuva / katman | **Yuva 1–5** | "Yuva 2'deki resmin üzerine yazılır." |
| Özelleştir | **Üstüne bilgi ekle** (adım 2, isteğe bağlı) | "Önizlemede sürükleyerek taşıyın. Her öğe bir kez eklenir." |
| Kendiliğinden güncelle (pano) | **Resmi kendiliğinden güncelle** (Gelişmiş) | "En sık 30 dakikada bir; belleği yıpratır, gerekmedikçe açmayın." |
| Standdaki her şeyi sil… | **Standdaki her şeyi sil** (Gelişmiş) | "Yaklaşık 55 sn sürer, geri alınamaz." |
| Süreci kapat (iot_driver) | aynı düğme | "Orijinal Ajazz programının arka plan süreci (iot_driver) açık kalmış; fare bu yüzden görünmüyor." |
| Yedek ve hakkında | **Uygulama** | — |
| Pil ve gösterge | **Bildirimler** | — |
| Arka plan çalışıyor / çalışmıyor / "Arka plan parçası" | **Arka plan hizmeti** · **● Çalışıyor** rozeti | "Ayarları fareye uygular; pil ve DPI göstergesi de onunla çalışır." |

## 8. Bilerek kaldırılan / gizlenen / taşınan

- **Üst sekmeler, üst marka/rozet bandı, tam genişlik alt şerit** → kenar çubuğu + bağlantı kutusu + 32 px durum satırı. "Geri al/Kaydet" yalnız hata/kaydedilmemiş durumunda durum satırında görünür (kendiliğinden uygulama 600 ms korunur; yalnız ekran gönderimi açık düğmedir).
- Fare/Tuşlar'daki satır içi "Profil:" bloğu → sayfa başlığının sağ eylem alanı.
- Fare sayfasında "Vurgulu kademe…" ipucu ve ayrı "Uyku" kartı → Tepki kartının son satırı.
- Pil sayfasındaki "Windows açılınca başlat" → Uygulama > Başlatma.
- Profiller: "1 ·/2 ·" numaralı kartlar, "Oyun değişince profil … ms" satırı (→ Gelişmiş).
- Ekran: "Özelleştir" açılır başlığı, ayrı saat kartı, yuva ipuçları, sürekli görünen "Standdaki her şeyi sil…" bağlantısı, "Stand bağlı ✓" satırı (→ başlıkta rozet), uzun yıpranma notları → tek uyarı satırı + **Gelişmiş…** penceresi. GIF/resim ayrı mod değil: aynı bırakma alanı, dosyanın türü belirler.
- Tuşlar: "Diğer (değiştirilmeyen kod)" girdisi yalnız cihazdan okunan bilinmeyen kod varsa görünür (davranış korunur, arayüz yine tek seçici).
- Tüm sayfalarda tekrarlanan "Ayarlar henüz yüklenmedi…" metni tek bileşene iner (yerleşim aynı).
- **Hiçbir özellik silinmedi**: DPI 8 düzey (50–42000/50) + etkin düzey, hız, tıklama gecikmesi 2–10 ms, kaldırma D/O/Y, düz çizgi, 2.4G uyku, 6 tuş + tüm türler (sol tık korumalı), profil oluştur/kopyala/yeniden adlandır/sil/varsayılan/sabitle/oyun bağı, ekran (resim/GIF/kırp-sığdır/önizleme/yuva 1–5/gönder/öğeler en çok bir kez/silme/saat eşitleme/otomatik pano ≥30 dk), pil eşikleri + OSD (konum, süre, aç-kapa), yedek/geri yükleme, açılışta başlatma, sürüm, bağlantı, "Süreci kapat".

## 9. Uygulama ve doğrulama notları (kısa)

- Yeni ortak bileşenler: `SideNav` + `NavItem`, `PageHeader`, `SettingRow` (etiket/yardımcı/denetim yuvası), `SegmentedControl` (mevcut), `Banner`, `Pill`, `Step` (Ekran), `WizardShell` (kurulum). Mevcut `Card`, `Toggle`, `Slider`, `SpinBox`, `ComboBox`, `Button` yeni belirteçlerle güncellenir; geri çağrılar/`*State` global'leri değişmez.
- Bellek: yeni bileşenler yalnız düz `Rectangle`/`Text`; önizlemede tek `Image` (mevcut). Ekran sayfası ölçümü (27 MB özel) değişmez; hedef < 50 MB korunur. Kurulum sihirbazı ayar penceresinden küçüktür.
- 800 px: kenar çubuğu 200 + içerik 600; Genel bakış 2×2 kutuları ~270 px; Fare "Güncelleme hızı" segmentli seçici 250 px'e sığar (7×34 px, 12 px yazı) — kontrol edilecek; sığmazsa açıklama satırı kısalır, denetim aynı kalır.
- Her adımın sonunda maketle ekran görüntüsü karşılaştırması (açık + koyu, 800 + 960).


## 10. İkinci görüş sonrası revizyonlar (Gemini Neon) ve Slint uygulanabilirlik notları

Yukarıdaki bölümler bu revizyonlarla güncellendi; özet:

- **Ekran 800×540:** adım numarası başlık satırında; yalnız "gönder çubuğu" (yuva + düğme + durum) sabit; yuvalar 40 px; maketin boyut anahtarına 540 px yükseklik seçeneği eklendi ve denendi (önizleme 1,25×, adım alanı kayar).
- **Çipler:** eklenmişe tıklama = seç; ✕/"Kaldır" = kaldır; ok tuşları 1 px, sürükleme, köşe/ortala hizalama; Yazı metin kutusu ayrı satırda.
- **Profiller:** "Fareye uygula" geri geldi; Fare/Tuşlar'da "Yalnız 'X' profiline kaydedilir · Etkinleştir" şeridi.
- **Fare/Genel bakış/Tuşlar/Bildirimler:** kısa Hz etiketleri; parçalı DPI kaydırıcısı; yakalama ipucu düğmenin içinde; Genel bakış'ta en çok 5 profil + "Tüm profiller →"; bağlı değilken yalnız canlı eylemler pasif; **uzun hatalar her zaman üst bantta** (kırmızımsı `danger-bg` bant: ileti + "Yeniden dene" + "Kapat"), 32 px durum satırında yalnız kısa "⚠ Uygulanamadı — ayrıntı üstte"; pil eşikleri tek blok.
- **Sihirbaz:** her yerde aynı denetim kalıbı (sağa hizalı anahtar, onay kutusu yok); kaldırma onayı uyarı rengine döner; ayar penceresinden açılınca "pencere kapanır" notu; hoş geldiniz sayfasında canlı orijinal-program uyarısı + "Programı kapat"; ilerlemede tek çubuk + tek satır.
- **Adlar:** "Güncelleme hızı (Hz)", "Arka plan hizmeti", "İşlev / Seçenek", "Hiçbir bağlı program açık değilken varsayılan olsun".

**Slint (yazılım çizici) uygulanabilirliği — kurallar:**
- **Kesik/noktalı kenarlık yok.** Bırakma alanı ve "+ Düzey ekle": 1 px düz `line` kenar + `bg` dolgu (üzerine gelince `selected`). (Maket de böyle çizer.)
- **Kısmi kenarlıklı dönen halka yok.** İlerleme için yalnız çubuk + metin; "çalışıyor" göstergesi gerekirse nokta/simge.
- **Yuvarlak kap içinde kırpma güvenilmez:** küçük resimler (yuva, dosya önizlemesi) keskin köşeli; yuvarlak köşeli kartın içine resim sığdırılırken resim, kartın iç boşluğu kadar içeride durur. İlerleme çubuğunun dolgusunun **kendi** `border-radius`'u vardır (kapta `clip` kullanılmaz).
- **Dosya sürükle-bırak:** pencereye dosya bırakma ayar penceresinde zaten uygulanmış (`ui/screen_page.rs`); bırakma kartı aynı zamanda tıklanabilir "Bilgisayardan resim/GIF seç" düğmesidir.
- **Yazı tipi:** Windows 10'da Segoe UI Variable yoktur; `default-font-family` listesinde "Segoe UI Variable Text" → "Segoe UI" geri düşüşü (mevcut kod zaten Segoe UI'ya düşer; Display boyutları için de aynı). Satır yükseklikleri iki fontta aynı kalacak şekilde seçildi.
- **Simgeler:** Windows 10'da Segoe MDL2 Assets kullanılır (mevcut `Theme.icon-font` eşlemesi). **Kod noktaları (özellikle Fare E962 ve Bildirimler E7ED, E91B, E7B8) Windows 11'de gözle doğrulanacak;** tutmayanlar için yedek olarak basit `Text` simgesi/harf kullanılır.
- **Performans:** önizlemede öğe sürüklerken ölçeklenmiş arka plan resmi **önbelleğe alınır** (bir kez 128×128'den ekran ölçeğine büyütülür; her harekette yeniden ölçeklenmez) ve yalnız öğe katmanı yeniden çizilir. Önizleme `image-rendering: pixelated` kalır.

## 11. Kurucu kontrolünden sonra verilen kararlar (tasarımcının kararı, kullanıcı itiraz edebilir)

1. **Kaynak önceliği:** Görünüş (ölçü, renk, yerleşim) için maket, davranış ve metinler için bu belge esastır. Çelişkide görünüşte maket, davranışta belge kazanır.
2. **Eksik veriler:** Genel bakış ve şeritlerin istediği alanlar (bağlantı türü, farede etkin profil, son yedek tarihi, stand bağlı mı) boru yanıtında yoksa `status` yanıtına **yalnız okunur, geriye uyumlu** alanlar eklenebilir; hub zaten bildiği bilgiyi döndürür, yeni cihaz sorgusu ya da yeni iş parçacığı eklenmez. Alan yoksa kartta "—" gösterilir, kart gizlenmez.
3. **"Kaydedilmemiş" durumu:** Mevcut `model.rs` anlamı korunur. Otomatik uygulama başarısız olduğunda (bağlı değil, sürücü çalışıyor, hata) değişiklik kirli kalır; durum satırı "Uygulanamadı" + "Yeniden dene" / "Geri al" gösterir. "Geri al" son başarıyla uygulanan (hub'daki) yapılandırmaya döner.
4. **Küçük ekranlar:** 800×540 mantıksal en küçük boyuttur. Pencere bundan küçük kalırsa sayfa içeriği dikey kayar; Ekran sayfasındaki gönder çubuğu sayfanın altında sabit kalır, kayan kısım yalnız 1–2. adımlardır.
5. **Sihirbazın yeri:** Ayrı bir Slint giriş bileşeni (`ui/setup.slint`, ortak `theme`/`widgets` ile). Arka plan süreci hiçbir Slint penceresi örneklemez (bugünkü gibi). Kabul ölçütü: v0.2.5 ile aynı anda ölçülen arka plan boşta özel çalışma kümesi, ölçüm gürültüsü dışında artmaz.
6. **Güncelleme algılama:** Kayıt defterindeki Uygulamalar girdisinin `DisplayVersion` değeri (`install.rs` bugün yazıyor). Açılışta başlatma ve kısayol seçimlerinin mevcut durumu `Run` kaydından ve kısayol dosyalarının varlığından okunur. Girdi yoksa ama kurulum klasöründe exe varsa "güncelleme" sayılır, sürüm yazılmaz.
7. **Sürüm ve teslim:** Sürüm 0.3.0'a çıkar; ekranlar `CARGO_PKG_VERSION` kullanır. İş tek dalda (`faz/arayuz-v03`) adım adım yapılır; her adım derlenir ve kendi içinde çalışır kalır (eski sayfa, yenisi gelene kadar yeni iskeletin içinde durur). Sonda tek PR.
