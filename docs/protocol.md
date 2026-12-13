# AJ159 APEX protokol notları

Kaynak: `%LOCALAPPDATA%\Programs\AJAZZ Driver（R）\resources\app\dist\static\js\main_ace02afb.js` (orijinal sürücü 2.1.94).
"Doğrulandı" yazmayan her şey orijinal koddan çıkarılmış **varsayımdır**; Faz 1'de gerçek cihazla doğrulanır.

## Aygıtlar
| Aygıt | VID | PID | Arayüz |
|---|---|---|---|
| Stand / 2.4G alıcı ("AJAZZ 2.4G 8K") | 0x3151 | 0x5007 | usagePage 0xFF00, usage 2, feature report 65 bayt |
| Fare, kablolu | 0x3151 | 0x4026 | aynı |

## Paket
- 64 bayt yük (+ başta report id 0 → 65 bayt). Bayt 0 = komut.
- Akış: `SetFeature(paket)` → (isteğe bağlı bekleme) → `GetFeature()` → cevap.
- Sağlama türü `CheckSumType = {BIT7:0, BIT8:1, NONE:2}`. Sağlamayı orijinalde `iot_driver.exe` hesaplıyor (JS değil).
  - Varsayım: BIT7 → `buf[7] = 0xFF - (buf[0..7] toplamı & 0xFF)`, BIT8 → `buf[8] = 0xFF - (buf[0..8] toplamı & 0xFF)`. Doğrulanacak.
- Alıcı üzerinden fareye yönlendirme: `DangleDevType = {NONE:0, KEYBOARD:1, MOUSE:2}`; `iot_driver.exe` ekliyor. Uzun veri için alıcıya `0xFE, <uzunluk>` paketi gidiyor (`fe_24_set_next_pack_length`). Tel üstündeki biçim bilinmiyor.
- Kural: GET komutu = SET komutu | 0x80.

## Fare sınıfının komut tablosu (orijinalde `MOUSE_SET_OPTIONPARAM0` içeren tek sınıf)
SET_REV=0, GET_REV=128, SET_WIRELESS_SYNC=1, SET_RESERT=2, SET/GET_REPORT=4/132, SET/GET_PROFILE=5/133,
SET/GET_KBOPTION=6/134, SET/GET_KEYMATRIX=9/137, SET/GET_KEYENABLE=10/138, SET/GET_MACRO=11/139,
GET_INFOR=143, SET/GET_FN=16/144, SET/GET_DEBOUNCE=17/145, SET/GET_SLEEPTIME=18/146,
SET_USERGIFSTART=24, SET_USERGIF=25, SET/GET_OLEDOPTION=34/162, SETTFTLCDDATA=37, GETTFTLCDDATA=165,
SET_OLEDCLOCK=40, SET/GET_SCREEN_24BITDATA=41/169, SET/GET_OLEDEFFECT=43/171,
SET/GET_FLASHCHIPERASSE=44/172, GETOLED_VERSION=173, SET/GET_OLED_BOOT=48/176, SET/GET_OLED_BOOTSTART=49/177,
MOUSE_SET/GET_KEYMATRIX=80/208, MOUSE_SET/GET_FNMATRIX=81/209, MOUSE_SET/GET_USERPIC=82/210,
MOUSE_SET/GET_OPTIONPARAM0=83/211, MOUSE_SET/GET_OPTIONPARAM1=84/212, SET_DOWNCOUNT=85,
SET/GET_CONTROLRECOIL=96/224, BIGCMDDELAY=500 ms. Başka ailelerde: SETTFTFLASHDATA=50, GETTFTFLASHDATA=178.

## Pil
`getBattery`: 8 baytlık paket, `[0] = FEA_CMD_GET_BATTERY`, sağlama BIT7. Değer bu sınıfta tanımsız; başka ailelerde 130 ya da 131. Cevap: `[1]` yüzde, `[2]` durum (1 = şarj oluyor, 2 = dolu, diğer = şarjda değil), `[3]` `batteryLp`.

## Saat
`SET_OLEDCLOCK` (40): 64 bayt; `[8]`= yılın yüksek baytı, `[9]` = yılın düşük baytı, `[10]` ay, `[11]` gün, sonrası saat/dakika/saniye (sıra doğrulanacak).

## Stand ekranı
128×128, 16 bit renk (`isRgb:"16"`, büyük olasılıkla RGB565). `SETTFTLCDDATA` (37) başlığı: `[0]` komut, `[1]` geçerli kare, `[2]` kare sayısı, `[3]` kare gecikmesi; paket başına 56 bayt görüntü. Yuvalar `layer 1–5`.

## Yasak komutlar (asla gönderilmez)
0 SET_REV, 1 SET_WIRELESS_SYNC, 2 SET_RESERT, 44/172 FLASHCHIPERASSE, 48/176 OLED_BOOT, 49/177 OLED_BOOTSTART,
başka ailelerden 64, 65, 67, 68, 127, 192, 193, 195, 196.
