# ApexPanel — AJ159 APEX için hafif kontrol programı (Tasarım)

Tarih: 2026-12-13 · Durum: kullanıcı onayladı (2026-12-13)

## 1. Amaç ve neden

Kullanıcının Ajazz AJ159 APEX faresi ve ekranlı şarj standı (2.4G alıcı görevi de görüyor) var. Orijinal "AJAZZ Driver(R) 2.1.94" Electron ile yazılmış (136 MB exe + `iot_driver.exe` yardımcısı + gömülü Chromium), hantal ve eski görünümlü. İstenen: modern görünen, **çok az RAM** kullanan, orijinalin yerine geçen bir Windows programı ve orijinalde olmayan dört ek özellik:

1. Oyun açılınca profilin kendiliğinden değişmesi.
2. DPI değişince ekranda gösterge (OSD).
3. Pil azalınca uyarı.
4. Stand ekranını (128×128 TFT) kolayca düzenleme: hem programda ekranın güncel hâlini görmek, hem de istenen içeriği (kendi resmi/GIF'i ya da pil, DPI, saat gibi canlı bilgiler) kısıtsız koyabilmek.

## 2. Hedefler

- Orijinal programın fare için yaptığı temel ayarları yapabilmek (bkz. §6.1).
- Dört ek özelliğin tamamı.
- Arka plan parçası boştayken ≤ 8 MB RAM (çalışma kümesi), ~0 CPU.
- Ayar penceresi açıkken ≤ 50 MB RAM; kapanınca bu bellek tamamen geri verilir.
- Windows 11'e yakışan modern görünüm (Slint, Fluent stili, açık/koyu tema).
- Kurulum gerektirmeyen tek exe, ≤ 10 MB; yönetici izni gerektirmez.

## 3. Hedef olmayanlar

- Firmware güncelleme, bootloader işlemleri.
- Başka Ajazz/RongYuan cihazları, klavyeler.
- macOS/Linux.
- Hesap, bulut, analitik, internet bağlantısı (orijinal programda `universal-analytics` var; bizde hiç ağ trafiği olmayacak).
- Farede RGB ışık yok (orijinal tanım: `light.types: []`), ışık ayarı yapılmayacak.
- v1'de makro düzenleyici (tuşa makro atama sonraki sürüm; bkz. §10).

## 4. Karşı hedefler (çalışsa bile başarısızlık sayılır)

- Arka plan parçasının şişmesi (> 10 MB) ya da sürekli CPU tüketmesi.
- Cihazı bozmak: bootloader/flash silme/sıfırlama komutlarının yanlışlıkla gönderilmesi.
- Standın ya da farenin kalıcı belleğini sık yazarak yıpratmak (canlı ekran ve profil geçişi bu riski taşır; bkz. §8).
- Kullanıcının mevcut fare ayarlarını yedeksiz ezmek.
- Orijinal programla aynı anda çalışıp cihazla çakışmak.

## 5. Yaklaşımlar

| Yol | Tepside RAM | Pencere açıkken | Not |
|---|---|---|---|
| **A) Rust + Slint** — **seçildi** | ~3–6 MB | ~25–40 MB | Tek küçük exe, modern görünüm. |
| B) .NET + WinUI 3 | ~25–40 MB | ~80–120 MB | En yerli Windows 11 görünümü, ama belirgin şekilde ağır. |
| C) Tauri (web arayüz) | ~5 MB | 100+ MB (WebView2) | Elendi: orijinalin hantallığına geri dönüş. |

Kullanıcı A'yı seçti (2026-12-13): isteğin temeli az RAM, A görünümden ödün vermeden en hafif sonucu veriyor.

## 6. Kullanıcının karara bağladıkları

### 6.1 Temel ayarlar (orijinalin yerine geçmek için)
DPI kademeleri (8 kademe, 50–42.000, 50'şer adım) ve etkin kademe; tarama hızı (kablolu 125–1000 Hz, 2.4G ile 8000 Hz'e kadar — cihazdan doğrulanacak); tuş atamaları; debounce (orijinal arayüzde 2–10 ms); uyku süresi (0–60 dk); kaldırma mesafesi; eksen kilidi (orijinalde `banXY`). Kesin liste ve aralıklar cihazdan/orijinal koddan doğrulanır.

### 6.2 Oyuna göre profil
- Kullanıcı istediği kadar profil oluşturur (bilgisayarda saklanır). Bir profil §6.1'deki tüm ayarları kapsar.
- Bir oyunu (exe adı) bir profile bağlar. O oyunun penceresi öne gelince profil uygulanır; oyundan çıkınca (başka pencere öne gelince) varsayılan profile dönülür.
- Profil değişince DPI göstergesi profil adını da kısa süre gösterir.

### 6.3 DPI göstergesi (OSD)
- Farenin DPI tuşuyla değişiklik olunca ekranın alt ortasında yarı saydam küçük kutu ("1600 DPI" + kademe noktaları), ~1,5 sn sonra kaybolur.
- Konum, süre ve açık/kapalı ayarlanabilir.
- Bilinen sınır: oyun "özel tam ekran" modundaysa görünmez; "çerçevesiz pencere" modunda görünür. Kullanıcı bunu kabul etti.

### 6.4 Şarj uyarısı (kullanıcı onayladı)
- Tepsi simgesi pil yüzdesini gösterir.
- %20 ve %10'da Windows bildirimi. Eşikler ayarlanabilir.
- Her eşik bir boşalma döngüsünde bir kez uyarır (şarj olunca sıfırlanır).

### 6.5 Stand ekranı (128×128, 16 bit renk)
Kullanıcı "hangisini istersem onu yapabileyim, kısıtlama olmasın" dedi. Modlar:
1. **Resim:** PNG/JPG sürükle-bırak, kırp/ölçekle, gönder.
2. **GIF:** çok kareli animasyon (firmware'in kare sınırına kadar), kare süresi korunur.
3. **Canlı pano:** 128×128 tuval üzerine arka plan (renk ya da resim) ve serbestçe yerleştirilen parçacıklar: saat, tarih, pil, DPI, etkin profil, serbest metin. Arka plan parçası görüntüyü bilgisayarda çizer ve yalnızca bir değer değiştiğinde standa gönderir (saat için dakikada bir).
4. **Standın kendi saati:** firmware'in kendi çizdiği saat/tarih; program yalnızca saati eşitler.
- Programda **canlı önizleme:** standa en son gönderilen görüntü birebir gösterilir.

### 6.6 Orijinal program
Kullanıcı orijinali kapalı tutacak. Program açılışta orijinalin (`AJAZZ Driver（R）.exe`, `iot_driver.exe`) çalıştığını görürse uyarır ve cihaza yazmaz.

## 7. Mimari (kurucunun önerisi, kullanıcıya bildirildi)

- **Tek exe, iki süreç modu:**
  - `apexpanel.exe` (varsayılan) → **arka plan parçası**: Slint yüklemez. Saf Win32 (`windows` crate): tepsi simgesi, bildirimler, OSD penceresi (katmanlı Win32 pencere), öne gelen pencere takibi (`SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`, olay tabanlı, yoklama yok), HID iletişimi, stand ekranı çizimi. Cihazla konuşan **tek** süreç budur.
  - `apexpanel.exe --ui` → **ayar penceresi** (Slint). Tepsi simgesine tıklayınca açılır, ayrı süreçtir; kapanınca süreç biter, bellek tamamen geri verilir. Cihaza doğrudan dokunmaz; arka plan parçasıyla adlandırılmış boru (named pipe) üzerinden konuşur.
- Windows açılışında arka plan parçası başlar (HKCU `Run` kaydı, ayardan kapatılabilir).
- **Ayar dosyası:** `%APPDATA%\ApexPanel\config.toml` (profiller, oyun bağları, ekran düzeni, eşikler). Resimler aynı klasörde.
- **Proje klasörü:** `C:\ApexPanel` (yerel git deposu).

## 8. Cihaz protokolü — bilinenler ve bilinmeyenler

Kaynak: `%LOCALAPPDATA%\Programs\AJAZZ Driver（R）\resources\app\dist\static\js\main_ace02afb.js` (17 MB, küçültülmüş JS, okunabilir). Paketler JS'te kuruluyor, `iot_driver.exe`'ye gRPC-web ile (`/driver.DriverGrpc/sendRawFeature`, `readRawFeature`) gönderiliyor; o da HID feature report olarak yolluyor.

**Bilinenler**
- Alıcı/stand: VID `0x3151`, PID `0x5007` ("AJAZZ 2.4G 8K"); orijinalde `id:2350 name:"dangle_3950b" displayName:"APEX"`, `usagePage 0xFF00`, `usage 2`, `featureReportByteLength 65`; ekran `isRgb:"16"`, `kbW/kbH 128`, `layer ["1".."5"]`, `date:true`.
- Kablolu fare: VID `0x3151`, PID `0x4026`; `id:2349 name:"mouse_pan1080_g62b_screen_1k_8k_3950" displayName:"AJ159 APEX"`; DPI 8 kademe 50–42000/50; `otherSetting`: `deBounce:10, deBounceUiMin:2, sleep 0–60, defaultDPI [400,800,1200,1600,2400,3200,0,0], banXY, isCountdown, Silentheight3`.
- Paket: 64 bayt yük, ilk bayt komut. `sendRawFeature` bir `checksumtype` ve `dangledevtype` (alıcı üzerinden fareye yönlendirme; fare = 2) alıyor.
- İlgili komut sabitleri (orijinal koddaki adlarıyla; aynı ad farklı cihaz ailelerinde farklı değer alabiliyor, fare grubuna ait değer doğrulanmalı): `FEA_CMD_GET_BATTERY`, `MOUSE_SET/GET_KEYMATRIX (80/208)`, `MOUSE_SET/GET_FNMATRIX (81/209)`, `MOUSE_SET/GET_OPTIONPARAM0 (83/211)`, `OPTIONPARAM1 (84/212)`, `SET/GET_DEBOUNCE`, `SET/GET_SLEEPTIME (18/146)`, `SET/GET_REPORT`, `SET/GET_PROFILE`, `SET_OLEDCLOCK (40)` (saat baytları 8. bayttan itibaren), `SETTFTLCDDATA (37)` (başlık: komut, geçerli kare, kare sayısı, kare gecikmesi; paket başına 56 bayt görüntü verisi), `SETTFTFLASHDATA (50)`, `GETTFTLCDDATA (165)`, `SET_SCREEN_24BITDATA (41)`, `SET_USERGIFSTART (24)`, `SET_USERGIF (25)`.
- Pil seviyesi okunabiliyor (kullanıcı da doğruladı).

**Bilinmeyenler (ilk aşamada çözülecek)**
1. Her komutun tam bayt düzeni ve sağlama (checksum) türü.
2. `SETTFTLCDDATA` ile `SETTFTFLASHDATA` farkı: hangisi anlık ekrana, hangisi kalıcı belleğe yazıyor. **Canlı pano yalnızca kalıcı belleğe yazmayan yolla çalıştırılır.** Böyle bir yol yoksa canlı pano güncellemeleri seyrekleştirilir (yalnızca değer değişince, saat en sık dakikada bir) ve kullanıcıya yıpranma uyarısı gösterilir.
3. Fare DPI değişince alıcı bir giriş raporu (bildirim) yolluyor mu? Yoksa arka plan parçası etkin DPI'yı düşük sıklıkla sorar (ör. 4 Hz; yalnızca fare bağlıyken).
4. Farenin dahili (onboard) profil yuvası var mı? Varsa profil geçişi tam ayar yazmak yerine yuva değiştirerek yapılır (az yazma, hızlı geçiş). Yoksa profil geçişleri ~1 sn geciktirilir; hızlı alt-tab'larda yazma yapılmaz.
5. Stand ekranının içeriği geri okunabiliyor mu (`GETTFTLCDDATA`)? Okunamıyorsa önizleme, programın en son gönderdiği görüntüdür.

**Önerilen çözümleme yolu (kurucuya bırakıldı):** orijinal program `iot_driver.exe` ile yerel gRPC-web üzerinden konuştuğu için bu trafik kaydedilerek her işlemin gerçek paketleri birebir çıkarılabilir; JS'teki paket kurma fonksiyonlarıyla karşılaştırılır.

**Güvenlik kuralları (zorunlu)**
- Bootloader, flash silme, sıfırlama ve firmware komutları (`*BOOT*`, `FLASHCHIPERASSE`, `SET_RESERT`, `NORDIC_BOOT*` vb.) kodda bir **engel listesiyle** gönderilemez hâle getirilir.
- İlk yazmadan önce farenin tüm mevcut ayarları okunup `%APPDATA%\ApexPanel\backup-<tarih>.json` olarak saklanır; ayardan geri yüklenebilir.
- Protokol keşfi önce yalnızca okuma komutlarıyla yapılır.

## 8b. Kurucu kontrolünden sonra verilen kararlar (tasarımcının kararı, kullanıcı itiraz edebilir)

1. **Kalıcı belleğe yazmayan yol yoksa:** canlı pano kalır ama yalnızca seyrek değişen bilgilerle (pil, DPI, profil) ve yalnızca değer değişince güncellenir; saat parçacığı sunulmaz, yerine standın kendi saati kullanılır. Böylece §4'teki yıpratmama hedefi korunur. (§8'deki "dakikada bir" cümlesi yalnızca anlık-ekran yolu varsa geçerlidir.)
2. **Bellek ölçümü:** Görev Yöneticisi'ndeki *özel çalışma kümesi* (private working set). Sayısal sınırlar görsel süsten önce gelir: Slint çizici arka ucu bu sınırlara sığan seçilir (yazılım çizici ya da femtovg).
3. **Tuş atamaları v1 kapsamı:** orijinal programın bu fare için sunduğu atama türlerinin tamamı (fare tuşları, klavye tuşu ve kombinasyonları, medya/Windows kısayolları, DPI işlevleri, varsa Fn katmanı), makro hariç.
4. **Stand ekran yuvaları:** firmware birden çok yuva (`layer 1–5`) destekliyorsa hepsi yönetilir (her yuvaya ayrı içerik, yuva seçimi); desteklemiyorsa tek yuva.
5. **Ekran düzenleyici derinliği:** kullanıcı "kolay" ve "kısıtsız" istediği için tuval üzerinde fareyle sürükle-bırak ve boyutlandırma, resimde etkileşimli kırpma çerçevesi, birden çok kayıtlı tasarım. Çizim kodu tek bir ortak crate'te olur; arayüz önizlemesi ve arka plan parçası aynı kodla çizer.
6. **Kablolu + kablosuz:** iki HID aygıtı da yönetilir (fare ayarları hangisi bağlıysa ona, ekran verisi standa), tak-çıkar desteklenir. Profilde istenen tarama hızı saklanır, bağlantının desteklediği en yüksek değere kırpılarak uygulanır. Bluetooth modu v1 kapsamı dışı.
7. **Orijinal program sonradan açılırsa:** arka plan parçası bunu çalışırken de fark eder (hafif, seyrek kontrol), tüm HID trafiğini durdurup aygıtı bırakır, tepside durum gösterir; orijinal kapanınca kendiliğinden devam eder.
8. **Profiller:** (a) ilk çalıştırmada yedekten sonra farenin mevcut ayarları "Varsayılan" profile aktarılır. (b) Farenin DPI tuşuyla yapılan kademe değişikliği geçicidir, profile yazılmaz. (c) Tepsiden elle profil seçilip sabitlenebilir; sabitliyken otomatik oyun geçişi devre dışıdır, sabitleme kaldırılınca otomatik geçiş döner.

## 9. Kabul ölçütleri

- Arka plan parçası boşta ≤ 8 MB çalışma kümesi, CPU ortalaması ≈ 0.
- Ayar penceresi açıkken ≤ 50 MB; kapanınca süreç sonlanır.
- Exe ≤ 10 MB, yönetici izni istemez, ağ trafiği yok.
- Dört ek özellik ve §6.1 ayarları gerçek cihazda elle doğrulanmış.
- Protokol katmanı, paket kurma/çözme için birim testleriyle (gerçek cihaz olmadan) test edilir.

## 10. Kurucuya bırakılanlar

- Crate seçimleri (HID için `hidapi` ya da doğrudan Win32 HID; çizim için `tiny-skia` + gömülü yazı tipi; ayar için `serde` + `toml`).
- Arayüz yerleşimi ve OSD'nin görsel ayrıntıları (Fluent stili, açık/koyu tema).
- Boru protokolünün biçimi.
- Rust araç zinciri kurulumu (makinede Rust yok; Visual Studio 18 var, MSVC derleyicisi oradan kullanılabilir).
- Sonraki sürüm fikirleri (v1'de yok): makro düzenleyici, profile özel stand ekranı.
