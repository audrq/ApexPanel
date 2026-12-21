# AJ159 APEX protokol notları

Etiketler: **Doğrulandı (2026-12-13)** = gerçek cihazda ya da orijinal programın kaydedilmiş trafiğinde görüldü; **JS'ten, doğrulanmadı** = orijinal sürücünün (2.1.94) `main_ace02afb.js` dosyasından çıkarıldı; **Doğrulanmadı** = neden yanında yazılı.
Kayıtlar (`docs/captures/`): [write-probe.txt](captures/write-probe.txt) (Faz 2 yazma keşfi), [frida-iot-feature.txt](captures/frida-iot-feature.txt) (orijinal programın trafiği), [mouse-relay.txt](captures/mouse-relay.txt), [listen-dpi.txt](captures/listen-dpi.txt), [scan-dongle-bit7-inv.txt](captures/scan-dongle-bit7-inv.txt), [frida-hook.js](captures/frida-hook.js) (kayıt betiği).

## Aygıtlar ve arayüzler
| Madde | Durum |
|---|---|
| Stand/2.4G alıcı: VID 0x3151, PID 0x5007 | Doğrulandı (2026-12-13) |
| Komut arayüzü MI_02: usage_page **0xFFFF** (JS'teki 0xFF00 yanlış), usage 2, feature report 65 bayt (report id 0 + 64), giriş/çıkış raporu yok | Doğrulandı (2026-12-13) |
| MI_01 COL04: usage_page 0xFFFF, usage 1, 4 baytlık giriş raporu (bildirimler) | Doğrulandı (2026-12-13) |
| Fare, kablolu: VID 0x3151, PID 0x4026, aynı arayüz düzeni varsayımı | Doğrulanmadı: kablolu fare Faz 1'de denenmedi. Faz 3: `apexprobe wired-check --yaz` ile doğrulanacak; uygulamada `wired-write` bayrağıyla açılır (config.toml, varsayılan kapalı) |
| Orijinal sürücü süreci `iot_driver_v193.exe` (sonek sürüme göre değişir); koruma `iot_driver` ile başlayan `.exe` adlarını yakalıyor | Doğrulandı (2026-12-13) |

## Paket ve sağlama
| Madde | Durum |
|---|---|
| 64 bayt yük, bayt 0 komut; akış `SetFeature` sonra `GetFeature`; GET = SET \| 0x80 | Doğrulandı (2026-12-13) |
| BIT7: `p[7] = 0xFF - (p[0..7] toplamı & 0xFF)`; yanlış sağlamalı pakete alıcı cevap vermez | Doğrulandı (2026-12-13) |
| Röle komutları F7 ve FC sağlamasız (NONE); ötekilerin hepsi BIT7 | Doğrulandı (2026-12-13) |
| BIT8 (`buf[8]`) sağlama türü | JS'ten, doğrulanmadı |

## Geçerlilik kuralı (bayat tampon)
Alıcı cevap vermediği komutta `GetFeature` bir önceki cevabı döndürür. Cevap yalnızca `cevap[0] == gönderilen komut` ise geçerlidir. Doğrulandı (2026-12-13).

## Alıcı komutları
| Komut | Cevap / anlam | Durum |
|---|---|---|
| 165 GETTFTLCDDATA | `A5 01 00…`; görüntü verisi yok | Doğrulandı (2026-12-13) |
| 173 GETOLED_VERSION | `AD 04 01` = oledVersion 0x0104, flash 0 | Doğrulandı (2026-12-13) |
| 241 (0xF1, BIT7) | `F1 DF 06 00…`; orijinal ~8 sn'de bir soruyor | Doğrulandı (2026-12-13); anlamı bilinmiyor |
| 247 (0xF7, NONE) röle durumu | `[0]` 1 = fare cevabı hazır; `[2]` pil %; `[5]` işlenirken 0, boştayken 1; `[3]`=01, `[6]`=02 anlamsız | Doğrulandı (2026-12-13); `[3]`, `[6]` bilinmiyor |
| 252 (0xFC, NONE) röle oku | Fareden gelen 64 baytlık cevap | Doğrulandı (2026-12-13) |
| 253 (0xFD) durum | `AA 55 01 00…` | Doğrulandı (2026-12-13); `[2]` anlamı doğrulanmadı |
| `FE 40` (sonraki paket uzunluğu 64) ve `F6 05` | Orijinal açılışta gönderiyor; röle bunlar olmadan da çalıştı | Doğrulandı (2026-12-13); F6 anlamı bilinmiyor |

0xFE yasak listede kalır, F6 gönderilmez.

## Fareye röle akışı
Ek bayt ya da sarma yok. Doğrulandı (2026-12-13), orijinal programın trafiğiyle ve apexprobe ile.
1. Fare komutunu BIT7 ile `SetFeature` ile gönder; cevabını okuma.
2. `F7` (NONE) + `GetFeature`; `cevap[0] == 1` olana kadar ~60 ms arayla tekrarla (gözlenen bekleme 0,1-0,4 sn).
3. `FC` (NONE) + `GetFeature` = fare cevabı; geçerlilik `cevap[0] == fare komutu`.

## Fare cevapları
Yankılı cevaplarda `[0..8]` isteğin başlığının yankısıdır: `[7]` isteğin BIT7 sağlamasıdır (212 için `2B`, 211 için `2C`); cevap verisi için ayrı bir sağlama görülmedi. Doğrulandı (2026-12-13), `mouse-relay.txt`.

| Komut | Düzen | Durum |
|---|---|---|
| 128 GET_REV | `80 00 03 00…` | Doğrulandı (2026-12-13) |
| 143 GET_INFOR | `8F DB 06 00 00 05 00 70` | Doğrulandı (2026-12-13) |
| 212 OPTIONPARAM1 (istekte `[1]` = profil) | `[1]` profil, `[2]` etkin DPI kademesi (0 tabanlı), `[3]` kademe üst sınırı (8), `[8..24]` 8 DPI u16 LE (400, 800, 1200, 1600, 2400, 3200, 0, 0), `[24..40]` ikinci 8'li (büyük olasılıkla Y), `[40..64]` kademe renkleri (RGB). Profil 1 de cevap verdi (dahili yuva) | Doğrulandı (2026-12-13); ikinci 8'linin Y olması doğrulanmadı |
| 211 OPTIONPARAM0 | `[8]` profil, `[9]` tarama hızı (0x82 = 4000 Hz; 1=1000, 2=500, 4=250, 8=125, 0x81=8000, 0x84=2000), `[10]` debounce 4 ms, `[12..14]` bayraklar (0x0004 smooth), `[40..48]` uyku (bt 20 sn, 2.4G 300 sn), `[50]`/`[51]` x/y hassasiyet 0x64, `[52]` kaldırma 0, `[53]` açı yakalama 1. Çözücü aralıkları: bilinen hız kodu, debounce ≤ 50, hassasiyet 1–200, kaldırma ≤ 10, açı 0/1, profil ≤ 7 | Doğrulandı (2026-12-13); ışık `[24..32]` alt alanları çözülmedi |
| 208 KEYMATRIX | Komut yankısı YOK: veri bayt 0'dan başlar; 4 baytlık girişler (`01 00 F0 00`, `01 00 F1 00`, …). Geçerlilik yankıyla denetlenemez | Doğrulandı (2026-12-13) |
| 209 FNMATRIX | Yankısız; cevap `FF FF …` (Fn katmanı boş görünüyor) | Doğrulandı (2026-12-13) |
| 130, 131 | Tamamı sıfır (pil için fareye sorulmaz) | Doğrulandı (2026-12-13) |
| 133, 145, 146 | Yalnızca komut yankısı + sağlama; bu farede veri yok | Doğrulandı (2026-12-13) |

İkinci kayıtta orijinal program 211 ve 212 isteklerini bizimkiyle bayt bayt aynı gönderdi (`D3 …2C`, `D4 00 …2B`) ve aynı cevapları aldı; röle akışı ve bu iki çözücü orijinalle doğrulandı (2026-12-13).

Fare komut tablosu (orijinalde `MOUSE_SET_OPTIONPARAM0` içeren tek sınıf), JS'ten, doğrulanmadı (yalnızca yukarıda geçenler doğrulandı):
SET_REV=0, GET_REV=128, SET_WIRELESS_SYNC=1, SET_RESERT=2, SET/GET_REPORT=4/132, SET/GET_PROFILE=5/133,
SET/GET_KBOPTION=6/134, SET/GET_KEYMATRIX=9/137, SET/GET_KEYENABLE=10/138, SET/GET_MACRO=11/139,
GET_INFOR=143, SET/GET_FN=16/144, SET/GET_DEBOUNCE=17/145, SET/GET_SLEEPTIME=18/146,
SET_USERGIFSTART=24, SET_USERGIF=25, SET/GET_OLEDOPTION=34/162, SETTFTLCDDATA=37, GETTFTLCDDATA=165,
SET_OLEDCLOCK=40, SET/GET_SCREEN_24BITDATA=41/169, SET/GET_OLEDEFFECT=43/171,
SET/GET_FLASHCHIPERASSE=44/172, GETOLED_VERSION=173, SET/GET_OLED_BOOT=48/176, SET/GET_OLED_BOOTSTART=49/177,
MOUSE_SET/GET_KEYMATRIX=80/208, MOUSE_SET/GET_FNMATRIX=81/209, MOUSE_SET/GET_USERPIC=82/210,
MOUSE_SET/GET_OPTIONPARAM0=83/211, MOUSE_SET/GET_OPTIONPARAM1=84/212, SET_DOWNCOUNT=85,
SET/GET_CONTROLRECOIL=96/224, BIGCMDDELAY=500 ms. Başka ailelerde: SETTFTFLASHDATA=50, GETTFTFLASHDATA=178.

## Ayar yazma (Faz 2)
Yazma modu yalnızca 5 SET_PROFILE, 80 MOUSE_SET_KEYMATRIX (Faz 3, aşağıda "Tuş matrisi"), 83 MOUSE_SET_OPTIONPARAM0 ve 84 MOUSE_SET_OPTIONPARAM1'e izin verir (`safety::WRITE_ALLOWED`); Faz 4 ayrıca stand ekranı ve saat için 37, 40, 165 ekledi (bkz. "Stand ekranı"); yasak liste her modda geçerlidir. Paket düzenleri orijinal sürücünün `setMouseOption0/1` ve `setCurrentProfile` işlevlerinden alındı (JS, `main_ace02afb.js` ~13,75 MB ofseti); üçü de BIT7 sağlamalı ve fareye röleyle gider.

| Madde | Durum |
|---|---|
| 83: `[8]` profil, `[9]` hız kodu, `[10]` debounce, `[12..14]` bayraklar (bit0 lightOff, bit1 wheelLightOff, bit2 smooth, bit3 ledSelect, bit4 powerSaveMode), `[14]` buttonChange, `[15]` wheelToButton, `[16]` buttonToWheel, `[24..32]` ışık, `[32..40]` logo ışığı, `[40..48]` uyku (4×u16 LE saniye: bt, bt derin, 2.4G, 2.4G derin), `[50]`/`[51]` x/y hassasiyet, `[52]` kaldırma, `[53]` açı yakalama, `[54..60]` pil renkleri, `[60]` şarj anahtarı; düzen 211 cevabıyla aynı | Doğrulandı (2026-12-13): değişikliksiz geri yazma, hız ve debounce değişimi geri okumayla |
| 84: `[1]` profil, `[2]` etkin kademe, `[3]` kademe sayısı, `[8..24]` X, `[24..40]` Y (X ile aynı yazılır), `[40..64]` renkler; düzen 212 cevabıyla aynı | Doğrulandı (2026-12-13): DPI kademe değişimi X ve Y'de birlikte göründü |
| SET'e röle cevabı (ack) gelmez: F7 900 ms içinde hazır olmaz. Yazma yalnızca geri okumayla doğrulanır | Doğrulandı (2026-12-13) |
| Dahili profil yuvaları: 5 SET_PROFILE `[1]` yuva ile etkin yuva değişir (133 `[1]` ve 211 `[8]` yeni yuvayı gösterir); her yuvanın kendi ayarları var (yuva 1 fabrikada 1000 Hz) | Doğrulandı (2026-12-13), yuva 0 ve 1 ile |
| SET 84 yalnızca etkin yuvaya yazar; paketteki `[1]` yok sayılır. 212 `[1]=N` ile N. yuva okunur | Doğrulandı (2026-12-13) |
| 212 `[3]` etkin yuvanın kademe sayısı alanı (yuva 0 etkinken 8, yuva 1 etkinken 6; hangi yuva okunursa okunsun) | Doğrulandı (2026-12-13); kademe sayısı değişince `[3]`'e yeni uzunluk yazılması orijinal arayüzün `currentDPIMax`'ine dayanıyor, kademe sayısını değiştiren yazma denenmedi |
| Yuva sayısı: 212 `[1]=0..7` hepsi geçerli cevap veriyor; yalnızca 0 ve 1'e geçiş denendi | Kısmen doğrulandı |

## Tuş matrisi (Faz 3)
Kayıt: [keymatrix.txt](captures/keymatrix.txt). Keşif aracı: `apexprobe keys`, `apexprobe set-key` (yalnızca indeks 1..=4, `--yaz` ve 208 kaydı olan yedek şart). Kod: `apex_proto::keys`, `device/keys.rs`.

| Madde | Durum |
|---|---|
| 208 GET: `[1]` yuva, BIT7, röle. Cevap komut yankısız, 64 bayt = 16 x 4 baytlık giriş; yuva 0 ve 1 fabrikada aynı: 0 `01 00 F0 00` sol, 1 `01 00 F1 00` sağ, 2 `01 00 F2 00` orta, 3 `01 00 F4 00` ileri, 4 `01 00 F3 00` geri, 5 `14 00 00 00` DPI döngüsü, 6–11 `00 00 00 00`, 12 `01 00 F9 01`, 13 `01 00 F9 FF`, 14 `01 00 F5 01`, 15 `01 00 F5 FF` | Doğrulandı (2026-12-13) |
| 208 `[1]` yuvayı seçer: yuva 1'e yazılan değişiklik yuva 0 okumasında görünmedi, tersi de | Doğrulandı (2026-12-13), yalnızca indeks 3 ve yuva 0/1 ile |
| 80 SET: `[1]` yuva, `[2]` giriş indeksi (0..=15), `[7]` BIT7, `[8..12]` 4 baytlık kod; bir pakette bir tuş. SET'e ack gelmez (F7 hazır olmaz), yazma geri okumayla görülür | Doğrulandı (2026-12-13): indeks 3 için değişikliksiz geri yazma, `01 00 F4 00` -> `01 00 F3 00` ve geri, yuva 0 ve 1'de |
| 80 `[1]` yok sayılmaz: etkin olmayan yuvaya (etkin 0 iken yuva 1) yazdı, etkin yuva ve öteki yuvanın matrisi değişmedi. 84'ten farkı budur; yuva geçişi gerekmez | Doğrulandı (2026-12-13), indeks 3 ile |
| Yazma yalnızca hedef girişi değiştirdi; 16 girişin öteki 15'i ve ham 64 bayt aynı kaldı | Doğrulandı (2026-12-13), indeks 3 ile |
| Kod anlamları: `[0,0,0,0]` devre dışı; `[1,0,F0..F4,0]` fare tuşları (sol, sağ, orta, geri F3, ileri F4); `[1,0,F5,01]`/`[1,0,F5,FF]` tekerlek yukarı/aşağı; `[20,0,n,0]` DPI (0 döngü, 1 artır, 2 azalt, 4 geçici/sniper); `[0,mod,k1,k2]` klavye (mod: 0, 224 Ctrl, 225 Shift, 226 Alt, 227 Win; k1/k2 HID kodları); `[3,lo,hi,0]` tüketici (medya) kodu u16 LE | Fare tuşları ve DPI döngüsü: varsayılan matristen okunarak doğrulandı. `F3`/`F4` yazımı (ileri <-> geri) geri okumayla doğrulandı. Öteki kodlar (klavye, medya, DPI artır/azalt/sniper, tekerlek yazımı): JS'ten, doğrulanmadı |
| Yazılan atamanın gerçek tıklamada etkisi (ör. ileri tuşunun artık "geri" göndermesi), kalıcılığı (güç döngüsünden sonra), indeks 3 dışındaki girişlerin yazımı, yuva 2..=7 | Doğrulanmadı: fiziksel tuşa basılmadı, öteki girişlere yazılmadı |
| 12/13 `01 00 F9 01/FF` (büyük olasılıkla yatay tekerlek), 14/15 tekerlek; arayüzde gösterilmez, yazılmaz | Anlamı doğrulanmadı |
| Makro `[9,..]`, ateşleme `[11,..]`, yerleşik profil işlevleri `[8,..]`; Fn katmanı (81/209) | Kapsam dışı; 81 yazma izin listesinde yok |

Uygulama kuralları: programın düzenlediği girişler 0..=5 (`USER_KEYS`); atamada sol tık (`01 00 F0 00`) 6 girişin birinde kalmalıdır ve her giriş desteklenen bir tür olmalıdır (devre dışı, fare düğmesi, tekerlek, DPI, klavye, tüketici; makro/ateşleme/yerleşik işlev ya da tanınmayan kod yazılmaz; config doğrulaması ve `apply_keys` ikisi de reddeder). Sol tık yer değiştiriyorsa önce yeni sol tık girişi yazılır ve geri okumayla doğrulanır, ancak ondan sonra eskisi ezilir (matriste sol tık hiçbir ara anda kaybolmaz); profil uygularken yazmadan önceki (doğrulanmış) matriste sol tık yoksa hiçbir şey yazılmaz. Yazmadan önce 208 okunur (bayat/yabancı tampon `matrix_plausible` ile reddedilir; makro 9, ateşleme 11, yerleşik işlev 8 gibi tanımlı türlerle başlayan gerçek matrisler geçerlidir), yalnızca farklı girişler yazılır, sonra 208 yeniden okunur: 0..=5 istenen değerde, 6..=15 öncekiyle aynı olmalı. Yazma hatasında ya da uyuşmazlıkta geri alma İKİ AŞAMALIDIR ve geri alınacak küme okumadan değil GÖNDERİLEN girişlerden türer: önce sol tıkı geri getiren girişler yazılıp okunarak doğrulanır; doğrulanamazsa ya da bir yazma hata verirse (uyku/başarısızlık dahil) kalan girişlere dokunulmaz ve hata döner; sonra geri kalanlar yazılır. Yazmadan sonraki 208 okuması geçersiz cevap verirse uyuşmazlık gibi geri alınır; fare uyuyorsa geri alma yapılmaz, profil bekler ve yeniden uygulamada fark yeniden çıkarılır. Cihaz kopması ya da orijinal sürücü görülürse geri alma ve okuma yapılmadan hemen durulur. Kablolu bağlantıda tuş matrisi (80) `wired-write` açıkken de yazılmaz (wired-check 80'i sınamıyor): profil uygulamasında ve geri yüklemede tuşlar uyarıyla atlanır. Yedek yuva 0 için `208`, yuva 1 için `208_p1` kaydı taşır; kaydı olmayan yuvanın özgün matrisi ilk tuş yazımından önce yedeğe eklenir, VAR olan geçerli kayıt hiçbir zaman ezilmez. Bir yuvanın 208 okuması yedek alınırken geçersizse bir kez yeniden okunur; yine geçersizse yedek alınır ama o yuvanın kaydı yazılmaz (ilk tuş yazımından önce doğrulanmış okumayla eklenir). Eski sürümlerin yazdığı `GEÇERSİZ: <hex>` kaydı doğrulanmış okumayla değiştirilir; başka biçimde bozuk kayıt o yuvanın tuş yazımını engeller. ApexPanel bir yuvaya ilk kez tuş yazdığında yuva yedek dosyasının köküne `"tus_yazilan_yuvalar": [..]` olarak işlenir; `keys` alanı boş bir profil yuvayı yedekteki özgün matrise yalnızca bu listedeki yuvalar için döndürür (kullanıcının başka araçla yaptığı değişikliklere dokunulmaz; özgün kayıtlar değişmez). Yedekten geri yüklemede tuşlar `Restore` kipiyle yazılır: yedekteki girişler tanımlı herhangi bir tür olabilir, mevcut matriste sol tık olmasa da (yeni sol tık girişi önce, doğrulamalı) yazılır; bir yuvanın tuş hatası uyarıya çevrilir ve döngü sürer; geri yüklemeden sonra liste boşaltılır. `apexprobe backup` kayıtları `YANKISIZ:` önekiyle yazar; `208`/`208_p<N>` okunurken önek soyulur (yankılı 211/212 için kabul edilmez). `keys` boş profilin özgün matrise dönüşü tanımlı her türü (makro dahil) kabul eder ama yazmadan önceki matriste sol tık aranır. Kabloda (1000 Hz üstü hız desteklenmez) yedekten geri yüklemede hız 1000 Hz'e kırpılır ve uyarı verilir. Eski yedekte `208_p1` (ya da hiç 208) yoksa geri yüklemede o yuvanın tuşları geri yüklenmez ve uyarı verilir. `apexprobe backup` her iki kaydı alır; `set-key` yalnızca yuva 0 ve 1 kabul eder ve `--yaz` için hedef yuvanın kaydını arar.

## Pil
Pil yüzdesi alıcının F7 cevabında `[2]` baytında (gözlenen 0x57-0x5B = 87-91, yavaşça değişiyor); orijinal program pili bu yolla okuyor. Kullanıcı teyidi (2026-12-13, ikinci kayıt): orijinal program pili yüzde değil çubuk olarak gösteriyor; kullanıcı ~%75–90 okudu, aynı anda F7[2] = 0x56 = 86 → tutarlı. Fare uykudayken (röle hazır olmuyor) F7[2] geçerli görünen bir değer döndürüyor (2026-12-13: uyanıkken 85, uykudayken 93); bu yüzden program fare uykudayken pili 'bilinmiyor' gösterir. Fare tamamen kapalıyken de aynı: röle hazır olmuyor ve F7[2] son bilinen değeri döndürüyor (2026-12-13, kullanıcı fareyi kapattı: 92). Doğrulandı. Durum (şarj/dolu) baytı bilinmiyor.
JS'teki GET_BATTERY (130/131; `[1]` yüzde, `[2]` durum, `[3]` batteryLp) bu farede kullanılmıyor (fare boş cevap veriyor); JS'ten, doğrulanmadı.

## DPI bildirimi
MI_01 COL04 giriş raporu: `05 0C <kademe> 00` (kademe 0 tabanlı), ardından `05 0F 01 00` ve `05 0F 00 00`. Doğrulandı (2026-12-13), `listen-dpi.txt`.

## Saat
`SET_OLEDCLOCK` (40, BIT7), orijinalin trafiğinden: `28 00 00 00 00 00 00 D7 07 EA 0C 0D 11 38 17`. `[7]` sağlama, `[8..9]` yıl büyük-endian, `[10]` ay, `[11]` gün, `[12]` saat, `[13]` dakika, `[14]` saniye, kalanı 0. Alıcının kendisine gider (röle yok), cevap okunmaz. Düzen kayıtla doğrulandı (2026-12-13); ApexPanel'den cihaza yazma henüz elle denenmedi (Faz 4 listesi). 40'ın flash'a yazıp yazmadığı bilinmiyor, bu yüzden seyrek gönderilir (bağlanınca, günde bir, sistem saati atlayınca; en sık dakikada bir).

## Stand ekranı
Kaynak: orijinal sürücünün JS'i (`setTFTLCDDataRGBImg`, `getTFTLCDDataRGBImg`, `kan`). JS'ten çıkarıldı; sabit resim yolu cihazda doğrulandı (aşağıda), GIF doğrulanmadı. Kod: `apex_proto::screen`, `apexpanel/src/device/screen.rs`.

| Madde | Değer |
|---|---|
| Ekran | 128×128, RGB565 **büyük-endian**, piksel sırası **SÜTUN öncelikli** (x dış, y iç); yalnızca `left..right` × `top..bottom` (sağ/alt hariç) dikdörtgeni gönderilir |
| 165 hazırlık (18 baytlık başlık, BIT7) | `[1]` kare/katman, `[2]` kare sayısı, `[3]` kare gecikmesi ms, `[4..6]` veri uzunluğu düşük 16 bit LE, `[8..12]` left/top/right/bottom düşük bayt, `[12..16]` yüksek bayt, `[16..18]` uzunluk yüksek 16 bit |
| 165 cevabı | `[0]`=165, `[1]`=1 hazır; değilse 100 ms arayla yeniden (ApexPanel en çok 3 kez; orijinal 10) |
| 37 veri (BIT7) | `[1..4]` başlıktakiyle aynı, `[4..6]` paket sırası u16 LE, `[6]` geçerli bayt (<=56), `[8..64]` veri; 3 ms arayla (orijinalde 1 ms bekleme + ara servis gecikmesi), cevap okunmaz |
| Sabit resim | kare sayısı 1, `[1]` = katman 0..4 |
| GIF | kare sayısı n (<=194), `[1]` = kare sırası; 165 yalnızca ilk kareden önce; dikdörtgen tüm karelerin birleşimi |
| Depolama | **flash** (kare sınırı 4096'lık kesimlerle hesaplanıyor; 172 `FLASHCHIPERASSE` ~55 sn'de ekranı siliyor). RAM'e anlık yazma yolu bulunamadı |
| 172 ekranı temizle | Orijinalin `dangle` sınıfının `setFlashChipErase` işlevi (bu stand `dangle_3950b`, tür `dangle`); **cihazda doğrulandı (2026-12-14: cevap `AC AA AA 55 55`)**. 64 bayt: `[0]`=172, `[7]` BIT7, kalanı 0; alıcının kendisine (röle yok). ~150 ms sonra cevap, başarı `[0..5]` = 172, 170, 170, 85, 85; orijinal ayrıca `05 2C 00 00` giriş raporunu "silme bitti" sayıyor. TÜM resim ve GIF'ler silinir, ~55 sn sürer, geri alınamaz. İlk deneme 44 ile yapıldı (fare ailesinin sınıfı): cevap gelmedi, tamponda eski F7 cevabı okundu |
| Geri okuma | yok (165 yalnızca hazır bayrağı döndürür) |
| Katman seçimi | gösterilen katmanı seçen bir komut bulunamadı |

Güvenlik: `WRITE_ALLOWED` = 5, 37, 40, 80, 83, 84, 165 (44 listede değil, ayrı kapıdan geçer); 165 bit7 taşısa da yazma sayılır (ReadOnly kipinde reddedilir); `check_packet` 37/40/165 yük sınırlarını denetler; bu komutlar fareye röleyle ve kablolu yoldan gönderilemez. Yıpranma sınırları (`logic/screen_policy.rs`): otomatik pano varsayılan kapalı, en az 30 dk arayla, günde en çok 24; elle gönderimde 10 sn; günde 50 yazmadan sonra her gönderim onay ister; değişmeyen içerik yazılmaz; sayaç yazmadan önce `%APPDATA%\ApexPanel\screen\log.json`'a işlenir. `apexprobe screen-test --yaz` ve `clock --yaz` bu sayacı artırmaz.

**Cihazda doğrulandı (2026-12-14, fotoğraf):** `screen-test --katman 5` ile 165 + 37 akışı, sütun öncelikli RGB565 büyük-endian düzeni ve katman yazımı doğru. 37 paketleri 1 ms arayla gönderilince alıcı bir kısmını sessizce kaçırıyor (görüntü parçalanıyor, sonda beyaz şerit); `apexprobe screen-tune` ile (tek kare, 586 paket) 5, 3 ve 2 ms düzgün çıktı (kare başına 3,5 / 2,3 / 1,7 sn); 1 ms arayla paket başına `GetFeature` okumak (`--oku`) da bozuk: cevap her seferinde bayat `A5 01` ve akış denetimi vermiyor. Uygulama ve keşif aracı `CHUNK_GAP_MS` = 3 kullanır (tam kare ~2,3 sn; 2 ms'lik sınıra bir adım pay).

**2026-12-21 (kullanıcı gözlemi):** 111.340 paket, başlangıçlar arası ort. 3,477 ms (en az 3,014), 387 sn, kullanıcı gözle doğruladı.

**Standdaki ekran sırası (kullanıcı gözlemi, 2026-12-14):** standdaki tuş üç ekran arasında sırayla geçiyor: GIF, sabit resim, saat. Saat görünümünü seçen bir komut yok; standın tuşu seçiyor. Orijinal arayüz sabit resim için katman 1-5 sunuyor (cihaz tanımı `layer 1-5`), ama tuş sırasında tek bir sabit resim ekranı var. Katman 5'e yazılan sınama deseni ekranda göründü. Katmanlar ayrı ayrı saklanıyor mu, yoksa stand yalnızca son yazılanı mı gösteriyor: **bilinmiyor**; arayüzdeki "Katman 1-5" seçimi bu netleşene kadar değiştirilmedi.

Açık (elle denemede bakılacak): 165'in silmeyi ne zaman yaptığı, katmanların davranışı, GIF'in resim katmanlarıyla aynı alanı kullanıp kullanmadığı (katman 5 yazımından sonra GIF ekranı hâlâ sırada), güç kesilince görüntünün kalıp kalmadığı.

## Tasarımdaki 5 bilinmeyenin durumu
| # | Bilinmeyen | Durum |
|---|---|---|
| 1 | Bayt düzeni ve sağlama | Çözüldü: BIT7 ve röle akışı |
| 2 | SETTFTLCDDATA ile SETTFTFLASHDATA farkı | Bu ailede 50 yok; 37 flash'a yazıyor (JS'ten çıkarım, cihazda doğrulanmadı) |
| 3 | DPI bildirimi | Var: COL04, `05 0C` |
| 4 | Dahili profil yuvası | Var: SET_PROFILE (5) ile yuva değişir, yazmalar etkin yuvaya gider (Faz 2) |
| 5 | Ekran içeriği geri okunabilir mi | Hayır: 165 yalnızca hazır bayrağı döndürüyor (JS + kayıt) |

## Yasak komutlar (asla gönderilmez)
Tek istisna 172: yalnızca yazma kipinde, birebir "ekranı temizle" paketi olarak ve yalnızca alıcıya (`safety::check_erase` + `Transport::erase_screen`; `check`/`check_packet` 172'yi reddetmeyi sürdürür). 44 yasak kalır.
0 SET_REV, 1 SET_WIRELESS_SYNC, 2 SET_RESERT, 44/172 FLASHCHIPERASSE, 48/176 OLED_BOOT, 49/177 OLED_BOOTSTART,
başka ailelerden 64, 65, 67, 68, 127, 192, 193, 195, 196. Ek olarak 0xFE (uzunluk bildirimi) ve F6 gönderilmez.
Alıcının kendi komut alanı (0xF0-0xFF) GET = SET | 0x80 kuralına uymaz (`FE 40`, `F6 05` ayar komutları). Güvenlik süzgeci bu aralıkta yalnızca F1, F7, FC, FD'ye izin verir; aralıktaki öteki her değer yasaktır (`safety::DONGLE_RANGE_ALLOWED`).

## Kaynaklar
- Orijinal sürücü 2.1.94: `%LOCALAPPDATA%\Programs\AJAZZ Driver（R）\resources\app\dist\static\js\main_ace02afb.js`
- Faz 1 planı: [docs/plans/2026-12-13-faz1-protokol-ve-cekirdek.md](plans/2026-12-13-faz1-protokol-ve-cekirdek.md)
- Kayıtlar: `docs/captures/` (üstteki bağlantılar)
