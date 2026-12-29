//! apexprobe komutları: okuma (GET) komutları ve `--yaz` ile korunan, doğrulamalı yazma komutları.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use apex_hid::{
    list, list_vendor_inputs, DeviceInfo, DeviceKind, HidError, Transport, VendorInput,
};
use apex_proto::cmd::{
    DONGLE_GET_STATUS, GET_BATTERY_CANDIDATES, GET_PROFILE, MOUSE_GET_KEYMATRIX,
    MOUSE_GET_OPTIONPARAM0, MOUSE_GET_OPTIONPARAM1, MOUSE_NO_ECHO, MOUSE_READ_COMMANDS,
    READ_COMMANDS, RELAY_STATUS,
};
use apex_proto::keys::{
    build_get_keymatrix, build_set_key, code_to_hex, matrix_entries, matrix_plausible,
    parse_code_hex, KeyAction, LEFT_CLICK, MATRIX_LEN, USER_KEYS,
};
use apex_proto::screen::{
    clock_packet, content_rect, data_packets, encode_pixels, erase_ok, erase_packet,
    prepare_packet, prepare_ready, ClockTime, FrameHeader, Rect, CHUNK_GAP_MS, SCREEN_H, SCREEN_W,
};
use apex_proto::{
    apply_checksum, check, decode_dongle_status, decode_dpi, decode_input_report, decode_options0,
    decode_relay_status, is_invalid_response, rate_code, set_options0, set_options1, set_profile,
    ChecksumAlgo, ChecksumPos, InputEvent, Options0Change, Options1Change, Packet, SafetyMode,
};
use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Debug)]
pub struct ProbeError(pub String);

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<HidError> for ProbeError {
    fn from(e: HidError) -> Self {
        ProbeError(e.to_string())
    }
}

impl From<std::io::Error> for ProbeError {
    fn from(e: std::io::Error) -> Self {
        ProbeError(format!("dosya hatası: {e}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DeviceArg {
    Dongle,
    Wired,
}

impl DeviceArg {
    fn name(self) -> &'static str {
        match self {
            DeviceArg::Dongle => "dongle",
            DeviceArg::Wired => "wired",
        }
    }
    fn kind(self) -> DeviceKind {
        match self {
            DeviceArg::Dongle => DeviceKind::Dongle,
            DeviceArg::Wired => DeviceKind::WiredMouse,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PosArg {
    Bit7,
    Bit8,
    None,
}

impl PosArg {
    fn name(self) -> &'static str {
        match self {
            PosArg::Bit7 => "bit7",
            PosArg::Bit8 => "bit8",
            PosArg::None => "none",
        }
    }
    fn pos(self) -> ChecksumPos {
        match self {
            PosArg::Bit7 => ChecksumPos::Bit7,
            PosArg::Bit8 => ChecksumPos::Bit8,
            PosArg::None => ChecksumPos::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AlgoArg {
    Inv,
    Sum,
}

impl AlgoArg {
    fn name(self) -> &'static str {
        match self {
            AlgoArg::Inv => "inv",
            AlgoArg::Sum => "sum",
        }
    }
    fn algo(self) -> ChecksumAlgo {
        match self {
            AlgoArg::Inv => ChecksumAlgo::InvertedSum,
            AlgoArg::Sum => ChecksumAlgo::Sum,
        }
    }
}

#[derive(Debug, Args)]
pub struct Common {
    #[arg(long, value_enum, default_value = "dongle")]
    pub device: DeviceArg,
    #[arg(long, value_enum, default_value = "bit7")]
    pub pos: PosArg,
    #[arg(long, value_enum, default_value = "inv")]
    pub algo: AlgoArg,
    #[arg(long, default_value_t = 10)]
    pub delay_ms: u64,
}

#[derive(Debug, Args)]
pub struct GetArgs {
    /// Komut numarası (onluk ya da 0x onaltılık)
    #[arg(value_parser = parse_u8)]
    pub cmd: u8,
    /// Paket baytı: i=v (i 1..=63), tekrarlanabilir
    #[arg(long = "byte", value_parser = parse_byte)]
    pub bytes: Vec<(usize, u8)>,
    #[command(flatten)]
    pub common: Common,
}

#[derive(Debug, Args)]
pub struct MgetArgs {
    /// Fare komutu (onluk ya da 0x onaltılık); BIT7 sağlamayla röleyle gönderilir
    #[arg(value_parser = parse_u8)]
    pub cmd: u8,
    /// Paket baytı: i=v (i 1..=63), tekrarlanabilir
    #[arg(long = "byte", value_parser = parse_byte)]
    pub bytes: Vec<(usize, u8)>,
    #[arg(long, value_enum, default_value = "dongle")]
    pub device: DeviceArg,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    #[arg(long, value_enum, default_value = "dongle")]
    pub device: DeviceArg,
}

#[derive(Debug, Args)]
pub struct ScanArgs {
    #[command(flatten)]
    pub common: Common,
    #[arg(long, default_value = "docs/captures")]
    pub out_dir: PathBuf,
}

#[derive(Debug, Args)]
pub struct ListenArgs {
    #[arg(long, value_enum, default_value = "dongle")]
    pub device: DeviceArg,
    #[arg(long, default_value_t = 30)]
    pub seconds: u64,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Aygıtları listele
    List,
    /// Tek okuma komutu gönder
    Get(GetArgs),
    /// Fareye alıcı üzerinden (röle) tek okuma komutu gönder
    Mget(MgetArgs),
    /// Alıcının röle durumunu (pil, hazır, boşta) bir kez oku
    Status(StatusArgs),
    /// Tüm okuma komutlarını dene, docs/captures altına yaz
    Scan(ScanArgs),
    /// Giriş raporlarını dinle
    Listen(ListenArgs),
    /// Tüm okuma cevaplarını %APPDATA%\ApexPanel altına yedekle
    Backup(Common),
    /// Ayarı değiştirmeden geri yaz (211 ya da 212) ve farkı doğrula; `--yaz` gerekir
    WriteSame(WriteSameArgs),
    /// DPI kademesini ve/ya da etkin kademeyi değiştir; `--yaz` gerekir
    SetDpi(SetDpiArgs),
    /// Tarama hızını değiştir; `--yaz` gerekir
    SetRate(SetRateArgs),
    /// Debounce süresini değiştir; `--yaz` gerekir
    SetDebounce(SetDebounceArgs),
    /// Tuş matrisini (208) oku; 16 girişi çözülmüş adlarıyla bas
    Keys(KeysArgs),
    /// Tek tuş girişini yaz (80); `--yaz` ve tuş matrisini içeren geçerli yedek gerekir
    SetKey(SetKeyArgs),
    /// Etkin profili oku (133)
    GetProfile,
    /// Etkin profili değiştir; `--yaz` gerekir
    SetProfile(SetProfileArgs),
    /// Kablolu fareyi (PID 0x4026) doğrudan okur; `--yaz` ile yazma yolunu üç adımda doğrular
    WiredCheck(WiredCheckArgs),
    /// Stand ekranına (128×128) sınama deseni yükle; `--yaz` gerekir
    ScreenTest(ScreenTestArgs),
    /// Standdaki TÜM resim ve GIF'leri sil (geri alınamaz, ~55 sn); `--yaz` gerekir
    ScreenErase(ScreenEraseArgs),
    /// En küçük güvenli paket aralığını ikiye bölerek bulur (her denemede sorar); `--yaz` gerekir
    ScreenTune(ScreenTuneArgs),
    /// Standın saatini yerel saatle eşitle; `--yaz` gerekir
    Clock(ClockArgs),
}

#[derive(Debug, Parser)]
#[command(
    name = "apexprobe",
    about = "ApexPanel keşif aracı (okuma; yazma yalnızca --yaz ve yedekle)"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

fn parse_num(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let r = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.parse::<u64>(),
    };
    r.map_err(|_| format!("geçersiz sayı: {s}"))
}

fn parse_u8(s: &str) -> Result<u8, String> {
    let n = parse_num(s)?;
    u8::try_from(n).map_err(|_| format!("0..=255 aralığında olmalı: {s}"))
}

fn parse_byte(s: &str) -> Result<(usize, u8), String> {
    let (i, v) = s
        .split_once('=')
        .ok_or_else(|| format!("i=v biçiminde olmalı: {s}"))?;
    let i = parse_num(i)?;
    let i = usize::try_from(i).map_err(|_| format!("index çok büyük: {s}"))?;
    Ok((i, parse_u8(v)?))
}

/// Güvenlik süzgecinden geçirip paketi kurar: önce `check`, sonra baytlar, en son sağlama.
pub fn build_request(
    cmd: u8,
    bytes: &[(usize, u8)],
    pos: PosArg,
    algo: AlgoArg,
) -> Result<Packet, ProbeError> {
    check(cmd, SafetyMode::ReadOnly).map_err(|e| ProbeError(e.to_string()))?;
    let mut p = Packet::new(cmd);
    for &(i, v) in bytes {
        if !(1..=63).contains(&i) {
            return Err(ProbeError(format!(
                "bayt index'i 1..=63 olmalı (0 komut baytı): {i}"
            )));
        }
        p.0[i] = v;
    }
    apply_checksum(&mut p, pos.pos(), algo.algo());
    Ok(p)
}

pub fn build_get(a: &GetArgs) -> Result<Packet, ProbeError> {
    build_request(a.cmd, &a.bytes, a.common.pos, a.common.algo)
}

pub fn hexdump(b: &[u8]) -> String {
    let mut s = String::new();
    for (row, chunk) in b.chunks(16).enumerate() {
        if row > 0 {
            s.push('\n');
        }
        let _ = write!(s, "{:02X}:", row * 16);
        for x in chunk {
            let _ = write!(s, " {x:02X}");
        }
    }
    s
}

fn hex_flat(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn validity(req: &Packet, r: &[u8; 64]) -> &'static str {
    if req.cmd() == DONGLE_GET_STATUS {
        return if r[0] == 0xAA && r[1] == 0x55 {
            "geçerli"
        } else {
            "geçersiz cevap (bayat tampon ya da boş)"
        };
    }
    // 212 cevabı istenen profili taşımalı (geç gelen başka profil cevabı geçerli sayılmaz).
    if is_invalid_response(req, r) || (req.cmd() == MOUSE_GET_OPTIONPARAM1 && r[1] != req.0[1]) {
        "geçersiz cevap (bayat tampon ya da boş)"
    } else {
        "geçerli"
    }
}

/// Röle (F7/FC) yalnızca alıcıda var; kablolu fareye röle komutu gönderilmez.
fn require_dongle(d: DeviceArg) -> Result<(), ProbeError> {
    if d == DeviceArg::Dongle {
        Ok(())
    } else {
        Err(ProbeError(
            "röle komutları yalnızca alıcıyla çalışır; kablolu farede röle yok".into(),
        ))
    }
}

fn pick_device(d: DeviceArg) -> Result<DeviceInfo, ProbeError> {
    list()?
        .into_iter()
        .find(|i| i.kind == d.kind())
        .ok_or_else(|| ProbeError(format!("'{}' türünde aygıt bulunamadı", d.name())))
}

pub fn run() -> Result<(), ProbeError> {
    match Cli::parse().command {
        Command::List => cmd_list(),
        Command::Get(a) => cmd_get(&a),
        Command::Mget(a) => cmd_mget(&a),
        Command::Status(a) => cmd_status(&a),
        Command::Scan(a) => cmd_scan(&a),
        Command::Listen(a) => cmd_listen(&a),
        Command::Backup(a) => cmd_backup(&a),
        Command::WriteSame(a) => cmd_write_same(&a),
        Command::SetDpi(a) => cmd_set_dpi(&a),
        Command::SetRate(a) => cmd_set_rate(&a),
        Command::SetDebounce(a) => cmd_set_debounce(&a),
        Command::Keys(a) => cmd_keys(&a),
        Command::SetKey(a) => cmd_set_key(&a),
        Command::GetProfile => cmd_get_profile(),
        Command::SetProfile(a) => cmd_set_profile(&a),
        Command::WiredCheck(a) => cmd_wired_check(&a),
        Command::ScreenTest(a) => cmd_screen_test(&a),
        Command::ScreenErase(a) => cmd_screen_erase(&a),
        Command::ScreenTune(a) => cmd_screen_tune(&a),
        Command::Clock(a) => cmd_clock(&a),
    }
}

fn cmd_list() -> Result<(), ProbeError> {
    let devs = list()?;
    if devs.is_empty() {
        println!("aygıt bulunamadı");
    }
    for d in devs {
        println!("{:?}  {}  {}", d.kind, d.product, d.path);
    }
    Ok(())
}

fn cmd_get(a: &GetArgs) -> Result<(), ProbeError> {
    let req = build_get(a)?;
    let info = pick_device(a.common.device)?;
    let t = Transport::open(&info)?;
    let resp = t.exchange(
        &req,
        SafetyMode::ReadOnly,
        Duration::from_millis(a.common.delay_ms),
    )?;
    println!("istek:\n{}\ncevap:\n{}", hexdump(&req.0), hexdump(&resp));
    println!("{}", validity(&req, &resp));
    if req.cmd() == DONGLE_GET_STATUS {
        match decode_dongle_status(&resp) {
            Ok(s) => println!("alıcı durumu: ham durum {}", s.raw_state),
            Err(e) => println!("alıcı durumu çözülemedi: {e}"),
        }
    }
    Ok(())
}

/// Fare komutlarının alıcı rölesi için sağlaması: BIT7, ters toplam.
fn build_mouse_request(cmd: u8, bytes: &[(usize, u8)]) -> Result<Packet, ProbeError> {
    build_request(cmd, bytes, PosArg::Bit7, AlgoArg::Inv)
}

fn cmd_mget(a: &MgetArgs) -> Result<(), ProbeError> {
    require_dongle(a.device)?;
    let req = build_mouse_request(a.cmd, &a.bytes)?;
    let info = pick_device(a.device)?;
    let t = Transport::open(&info)?;
    let resp = match t.exchange_mouse(&req, SafetyMode::ReadOnly) {
        Ok(r) => r,
        Err(HidError::InvalidResponse { expected, got, raw })
            if MOUSE_NO_ECHO.contains(&expected) =>
        {
            println!(
                "istek:\n{}\ncevap (ham):\n{}",
                hexdump(&req.0),
                hexdump(&*raw)
            );
            println!(
                "komut yankısı yok (beklenen {expected:02X}, ilk bayt {got:02X}); \
                 208/209 gibi komutlar veriyi bayt 0'dan başlatır"
            );
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    println!("istek:\n{}\ncevap:\n{}", hexdump(&req.0), hexdump(&resp));
    let label = validity(&req, &resp);
    println!("{label}");
    if label != "geçerli" {
        return Ok(());
    }
    match a.cmd {
        MOUSE_GET_OPTIONPARAM1 => match decode_dpi(&resp) {
            Ok(d) => println!(
                "DPI: profil {}, etkin kademe {} (0 tabanlı), üst sınır {}, kademeler {:?}",
                d.profile, d.active, d.max_stages, d.stages
            ),
            Err(e) => println!("DPI çözülemedi: {e}"),
        },
        MOUSE_GET_OPTIONPARAM0 => match decode_options0(&resp) {
            Ok(o) => println!("{o:?}"),
            Err(e) => println!("ayarlar çözülemedi: {e}"),
        },
        _ => {}
    }
    Ok(())
}

fn cmd_status(a: &StatusArgs) -> Result<(), ProbeError> {
    require_dongle(a.device)?;
    let info = pick_device(a.device)?;
    let t = Transport::open(&info)?;
    let resp = t.exchange(
        &Packet::new(RELAY_STATUS),
        SafetyMode::ReadOnly,
        Duration::from_millis(10),
    )?;
    println!("cevap:\n{}", hexdump(&resp));
    let s = decode_relay_status(&resp).map_err(|e| ProbeError(e.to_string()))?;
    println!(
        "hazır: {}, pil: %{} (yüksek olasılıkla; kullanıcı teyidi bekliyor), boşta: {}",
        s.ready, s.battery_percent, s.idle
    );
    Ok(())
}

/// Probe hatası: komut yankısı olmayan ham cevap ayrı tutulur (veri içerebilir).
enum ProbeFail {
    /// Yankısız olduğu bilinen komutun (208, 209) ham cevabı.
    NoEcho([u8; 64]),
    /// Yankısı beklenen komutta ilk bayt komut değil (bayat ya da yabancı tampon).
    Invalid([u8; 64]),
    Other(String),
}

impl std::fmt::Display for ProbeFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeFail::NoEcho(r) => write!(f, "komut yankısı yok: {}", hex_flat(r)),
            ProbeFail::Invalid(r) => write!(f, "geçersiz cevap: {}", hex_flat(r)),
            ProbeFail::Other(e) => f.write_str(e),
        }
    }
}

struct Probe {
    key: String,
    name: String,
    value: u8,
    request: Option<Packet>,
    result: Result<[u8; 64], ProbeFail>,
}

/// Okuma komutlarını (tekrarsız) sırayla dener; Timeout sonrası aktarımı yeniden açar.
fn probe_all(c: &Common, gap: Duration) -> Result<(DeviceInfo, Vec<Probe>), ProbeError> {
    let info = pick_device(c.device)?;
    let mut t = Transport::open(&info)?;
    let mut cmds: Vec<(String, u8)> = READ_COMMANDS
        .iter()
        .map(|(n, v)| (n.to_string(), *v))
        .collect();
    for v in GET_BATTERY_CANDIDATES {
        if !cmds.iter().any(|(_, x)| *x == v) {
            cmds.push((format!("GET_BATTERY_CANDIDATE_{v}"), v));
        }
    }
    if !cmds.iter().any(|(_, x)| *x == DONGLE_GET_STATUS) {
        cmds.push(("DONGLE_GET_STATUS".to_string(), DONGLE_GET_STATUS));
    }
    let mut out = Vec::new();
    for (i, (name, value)) in cmds.into_iter().enumerate() {
        if i > 0 {
            sleep(gap);
        }
        let (request, result) = match build_request(value, &[], c.pos, c.algo) {
            Err(e) => (None, Err(ProbeFail::Other(e.0))),
            Ok(p) => {
                let r = t.exchange(&p, SafetyMode::ReadOnly, Duration::from_millis(c.delay_ms));
                let timed_out = matches!(r, Err(HidError::Timeout));
                let r = r.map_err(|e| match e {
                    HidError::Timeout => ProbeFail::Other("TIMEOUT".to_string()),
                    e => ProbeFail::Other(e.to_string()),
                });
                if timed_out {
                    t = Transport::open(&info)?;
                }
                (Some(p), r)
            }
        };
        out.push(Probe {
            key: value.to_string(),
            name,
            value,
            request,
            result,
        });
    }
    Ok((info, out))
}

fn cmd_scan(a: &ScanArgs) -> Result<(), ProbeError> {
    let c = &a.common;
    let (info, probes) = probe_all(c, Duration::from_millis(50))?;
    let mut text = format!(
        "# apexprobe scan  aygıt={} ({})  pos={}  algo={}\n",
        c.device.name(),
        info.product,
        c.pos.name(),
        c.algo.name()
    );
    let (mut ok, mut fail, mut valid) = (0, 0, 0);
    for p in &probes {
        let req = p
            .request
            .as_ref()
            .map(|r| hex_flat(&r.0))
            .unwrap_or_default();
        let _ = writeln!(text, "{} ({}) istek: {}", p.name, p.value, req);
        match &p.result {
            Ok(r) => {
                ok += 1;
                let label = p.request.as_ref().map_or("geçerli", |q| validity(q, r));
                if label == "geçerli" {
                    valid += 1;
                }
                let _ = writeln!(text, "  cevap: {} [{label}]", hex_flat(r));
            }
            Err(e) => {
                fail += 1;
                let _ = writeln!(text, "  hata: {e}");
            }
        }
    }
    std::fs::create_dir_all(&a.out_dir)?;
    let path = a.out_dir.join(format!(
        "scan-{}-{}-{}.txt",
        c.device.name(),
        c.pos.name(),
        c.algo.name()
    ));
    std::fs::write(&path, text)?;
    println!(
        "{} komut: {ok} cevap ({valid} geçerli), {fail} hata. Yazıldı: {}",
        probes.len(),
        path.display()
    );
    Ok(())
}

/// Yedek cevaplarını kurar: geçersizler "GEÇERSİZ: <hex>" olarak işaretlenir; geçerli sayısını döndürür.
fn backup_answers(probes: &[Probe]) -> (serde_json::Map<String, serde_json::Value>, usize) {
    let mut map = serde_json::Map::new();
    let mut valid = 0;
    for p in probes {
        let v = match (&p.result, &p.request) {
            (Ok(r), Some(q)) if validity(q, r) == "geçerli" => {
                valid += 1;
                hex_flat(r)
            }
            (Ok(r), _) => format!("GEÇERSİZ: {}", hex_flat(r)),
            (Err(ProbeFail::NoEcho(r)), _) => format!("YANKISIZ: {}", hex_flat(r)),
            (Err(ProbeFail::Invalid(r)), _) => format!("GEÇERSİZ: {}", hex_flat(r)),
            (Err(e), _) => format!("HATA: {e}"),
        };
        map.insert(p.key.clone(), serde_json::Value::String(v));
    }
    (map, valid)
}

// (JSON anahtarı, komut adı, komut, ek baytlar)
type MouseItem = (String, String, u8, Vec<(usize, u8)>);

/// Röleyle okunacak fare komutları; OPTIONPARAM1 için profil 0 ve 1 ayrı (`212_p0`, `212_p1`),
/// KEYMATRIX için yuva 0 `208` (ek bayt yok) ve yuva 1 `208_p1` (`[1]` = 1).
fn mouse_items() -> Vec<MouseItem> {
    let mut items = Vec::new();
    for (name, v) in MOUSE_READ_COMMANDS {
        if *v == MOUSE_GET_OPTIONPARAM1 {
            for p in [0u8, 1] {
                items.push((format!("{v}_p{p}"), name.to_string(), *v, vec![(1, p)]));
            }
        } else if *v == MOUSE_GET_KEYMATRIX {
            items.push((v.to_string(), name.to_string(), *v, Vec::new()));
            items.push((format!("{v}_p1"), name.to_string(), *v, vec![(1, 1)]));
        } else {
            items.push((v.to_string(), name.to_string(), *v, Vec::new()));
        }
    }
    items
}

/// Fare okumalarını alıcıda röleyle, kablolu farede doğrudan yapar; yalnızca aygıt G/Ç zaman aşımında (`Timeout`) aktarımı yeniden açar
/// (açılamazsa hata yayılır, örn. orijinal sürücü çalışıyorsa).
fn probe_mouse(
    info: &DeviceInfo,
    device: DeviceArg,
    gap: Duration,
    delay: Duration,
) -> Result<Vec<Probe>, ProbeError> {
    let mut t = Transport::open(info)?;
    let mut out = Vec::new();
    for (i, (key, name, value, bytes)) in mouse_items().into_iter().enumerate() {
        if i > 0 {
            sleep(gap);
        }
        let (request, result) = match build_mouse_request(value, &bytes) {
            Err(e) => (None, Err(ProbeFail::Other(e.0))),
            Ok(p) => {
                let r = mouse_exchange(&t, device, &p, delay);
                if matches!(r, Err(HidError::Timeout)) {
                    t = Transport::open(info)?;
                }
                (Some(p), r.map_err(mouse_fail))
            }
        };
        out.push(Probe {
            key,
            name,
            value,
            request,
            result,
        });
    }
    Ok(out)
}

/// Röle hatasını yedek kaydına çevirir: "YANKISIZ" yalnızca yankısız olduğu bilinen komutlar için.
fn mouse_fail(e: HidError) -> ProbeFail {
    match e {
        HidError::InvalidResponse { expected, raw, .. } if MOUSE_NO_ECHO.contains(&expected) => {
            ProbeFail::NoEcho(*raw)
        }
        HidError::InvalidResponse { raw, .. } => ProbeFail::Invalid(*raw),
        HidError::Timeout => ProbeFail::Other("TIMEOUT".to_string()),
        e => ProbeFail::Other(e.to_string()),
    }
}

fn relay_status_hex(info: &DeviceInfo) -> String {
    let r = Transport::open(info).and_then(|t| {
        t.exchange(
            &Packet::new(RELAY_STATUS),
            SafetyMode::ReadOnly,
            Duration::from_millis(10),
        )
    });
    match r {
        Ok(r) => hex_flat(&r),
        Err(e) => format!("HATA: {e}"),
    }
}

/// Yedek belgesi. "fare" bölümü iki bağlantıda da aynı biçimde (211, 212_p0/212_p1, 208/208_p1, ...);
/// `durum_f7` yalnızca alıcıda vardır (röle).
fn backup_doc(
    tarih: &str,
    c: &Common,
    product: &str,
    cevaplar: (serde_json::Map<String, serde_json::Value>, usize),
    fare: (serde_json::Map<String, serde_json::Value>, usize),
    durum_f7: Option<String>,
) -> serde_json::Value {
    let mut doc = serde_json::json!({
        "tarih": tarih,
        "aygıt": format!("{} ({})", c.device.name(), product),
        "pos": c.pos.name(),
        "algo": c.algo.name(),
        "gecerli_sayisi": cevaplar.1,
        "cevaplar": cevaplar.0,
    });
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("fare_gecerli_sayisi".into(), fare.1.into());
        obj.insert("fare".into(), fare.0.into());
        if let Some(f7) = durum_f7 {
            obj.insert("durum_f7".into(), f7.into());
        }
    }
    doc
}

fn cmd_backup(c: &Common) -> Result<(), ProbeError> {
    let (info, probes) = probe_all(c, Duration::from_millis(50))?;
    let cevaplar = backup_answers(&probes);
    // Fare okumaları alıcıda röleyle, kablolu farede doğrudan yapılır (röle komutları kablolu
    // fareye gönderilmez); "fare" bölümü iki durumda da aynı biçimdedir.
    let mouse = probe_mouse(
        &info,
        c.device,
        Duration::from_millis(50),
        Duration::from_millis(c.delay_ms),
    )?;
    let fare = backup_answers(&mouse);
    let durum_f7 = (c.device == DeviceArg::Dongle).then(|| relay_status_hex(&info));
    let now = chrono::Local::now();
    let doc = backup_doc(
        &now.to_rfc3339(),
        c,
        &info.product,
        cevaplar,
        fare,
        durum_f7,
    );
    let appdata =
        std::env::var("APPDATA").map_err(|_| ProbeError("APPDATA ortam değişkeni yok".into()))?;
    let dir = PathBuf::from(appdata).join("ApexPanel");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("backup-{}.json", now.format("%Y%m%d-%H%M%S")));
    let json = serde_json::to_string_pretty(&doc).map_err(|e| ProbeError(e.to_string()))?;
    std::fs::write(&path, json)?;
    println!("{}", path.display());
    Ok(())
}

fn cmd_listen(a: &ListenArgs) -> Result<(), ProbeError> {
    let mut inputs: Vec<(String, VendorInput)> = Vec::new();
    let pid = a.device.kind().pid();
    for info in list_vendor_inputs()?.into_iter().filter(|i| i.pid == pid) {
        let label = format!(
            "{:04X}/{:04X}/{:04X}/{}",
            info.pid, info.usage_page, info.usage, info.interface_number
        );
        match VendorInput::open(&info) {
            Ok(v) => inputs.push((label, v)),
            Err(e) => eprintln!("atlandı <{label}>: {e}"),
        }
    }
    if inputs.is_empty() {
        return Err(ProbeError("dinlenecek vendor arayüzü yok".into()));
    }
    println!("dinlenen arayüzler (pid/usage_page/usage/interface_number):");
    for (l, _) in &inputs {
        println!("  {l}");
    }
    let mut inputs = inputs;
    let end = std::time::Instant::now() + Duration::from_secs(a.seconds);
    while std::time::Instant::now() < end {
        let mut failed: Vec<String> = Vec::new();
        for (label, v) in &inputs {
            match v.read_input(Duration::from_millis(20)) {
                Ok(Some(d)) => {
                    let note = match decode_input_report(&d) {
                        Some(InputEvent::DpiStage(n)) => format!("  DPI kademesi: {n}"),
                        _ => String::new(),
                    };
                    println!(
                        "{} <iface: {label}> {}{note}",
                        chrono::Local::now().format("%H:%M:%S%.3f"),
                        hex_flat(&d)
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("okuma hatası <{label}>: {e} (arayüz dinlemeden çıkarıldı)");
                    failed.push(label.clone());
                }
            }
        }
        inputs.retain(|(l, _)| !failed.contains(l));
        if inputs.is_empty() {
            return Err(ProbeError("dinlenecek arayüz kalmadı".into()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Yazma komutları. Hepsi `--yaz` olmadan yalnızca GET okur ve kurulacak SET paketini basar;
// `--yaz` ile de önce %APPDATA%\ApexPanel altında bir yedek aranır. Yalnızca alıcı + röle.
// ---------------------------------------------------------------------------------------------

/// Yazmadan sonra, geri okumadan önce beklenen süre.
const WRITE_SETTLE: Duration = Duration::from_millis(200);

#[derive(Debug, Args)]
pub struct WriteFlag {
    /// Paketi gerçekten gönder (yoksa yalnızca kurulacak paket basılır)
    #[arg(long)]
    pub yaz: bool,
}

#[derive(Debug, Args)]
pub struct WriteSameArgs {
    /// Okunacak ve değişiklik yapılmadan geri yazılacak ayar komutu: 211 ya da 212
    #[arg(value_parser = parse_write_same_cmd)]
    pub cmd: u8,
    /// Profil (yalnızca 212; verilmezse etkin profil)
    #[arg(long, value_parser = parse_profile)]
    pub profile: Option<u8>,
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct SetDpiArgs {
    /// Değiştirilecek kademe (0 tabanlı, mevcut kademelerden biri)
    #[arg(long, requires = "value")]
    pub stage: Option<usize>,
    /// Kademenin yeni DPI değeri (50..=42000, 50'nin katı)
    #[arg(long, requires = "stage")]
    pub value: Option<u32>,
    /// Etkin kademe (0 tabanlı)
    #[arg(long, value_parser = parse_u8)]
    pub active: Option<u8>,
    /// Profil (0..=7; verilmezse etkin profil)
    #[arg(long, value_parser = parse_profile)]
    pub profile: Option<u8>,
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct SetRateArgs {
    /// Tarama hızı (Hz): 125, 250, 500, 1000, 2000, 4000, 8000
    pub hz: u32,
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct SetDebounceArgs {
    /// Debounce (ms, 0..=50)
    #[arg(value_parser = parse_u8)]
    pub ms: u8,
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct KeysArgs {
    /// Okunacak yuva (0..=7); verilmezse 0 ve 1
    #[arg(long = "yuva", value_parser = parse_profile)]
    pub slot: Option<u8>,
}

#[derive(Debug, Args)]
pub struct SetKeyArgs {
    /// Yuva (yalnızca 0 ya da 1: cihazda yalnızca bu ikisi sınandı); 80 `[1]` olarak gönderilir
    #[arg(long = "yuva", value_parser = parse_key_slot)]
    pub slot: u8,
    /// Giriş indeksi: yalnızca 1..=4 (sol tık 0 ve DPI tuşu 5 keşif aracından yazılmaz)
    #[arg(long = "indeks", value_parser = parse_u8)]
    pub index: u8,
    /// 4 baytlık kod, ör. "01 00 F4 00"
    #[arg(long = "kod", value_parser = parse_key_code)]
    pub code: [u8; 4],
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct SetProfileArgs {
    /// Profil yuvası (0..=7)
    #[arg(value_parser = parse_profile)]
    pub slot: u8,
    #[command(flatten)]
    pub flag: WriteFlag,
}

fn parse_profile(s: &str) -> Result<u8, String> {
    let n = parse_u8(s)?;
    if n > 7 {
        return Err(format!("profil 0..=7 olmalı: {n}"));
    }
    Ok(n)
}

fn parse_key_slot(s: &str) -> Result<u8, String> {
    match parse_u8(s)? {
        n @ (0 | 1) => Ok(n),
        n => Err(format!("yuva yalnızca 0 ya da 1 olabilir: {n}")),
    }
}

fn parse_key_code(s: &str) -> Result<[u8; 4], String> {
    parse_code_hex(s)
        .ok_or_else(|| format!("kod 4 baytlık onaltılık olmalı (\"01 00 F4 00\"): {s}"))
}

fn parse_write_same_cmd(s: &str) -> Result<u8, String> {
    match parse_u8(s)? {
        c @ (MOUSE_GET_OPTIONPARAM0 | MOUSE_GET_OPTIONPARAM1) => Ok(c),
        c => Err(format!("yalnızca 211 ya da 212 olabilir: {c}")),
    }
}

fn err_text(e: impl std::fmt::Display) -> ProbeError {
    ProbeError(e.to_string())
}

/// Kurulan SET paketi; `changed` false ise ayar zaten istenen değerde ve paket gönderilmez.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub packet: Packet,
    pub changed: bool,
}

pub fn build_write_same(cmd: u8, reply: &[u8; 64]) -> Result<Plan, ProbeError> {
    let packet = match cmd {
        MOUSE_GET_OPTIONPARAM0 => {
            decode_options0(reply).map_err(err_text)?;
            set_options0(reply, &Options0Change::default()).map_err(err_text)?
        }
        MOUSE_GET_OPTIONPARAM1 => {
            set_options1(reply, &Options1Change::default()).map_err(err_text)?
        }
        c => return Err(ProbeError(format!("write-same yalnızca 211/212: {c}"))),
    };
    // write-same bilerek değişiklikçi değildir: sınama amaçlı yine gönderilir.
    Ok(Plan {
        packet,
        changed: true,
    })
}

fn plan_options0(reply: &[u8; 64], ch: &Options0Change) -> Result<Plan, ProbeError> {
    let packet = set_options0(reply, ch).map_err(err_text)?;
    let changed = packet != set_options0(reply, &Options0Change::default()).map_err(err_text)?;
    Ok(Plan { packet, changed })
}

pub fn build_set_rate(reply: &[u8; 64], hz: u32) -> Result<Plan, ProbeError> {
    rate_code(hz).ok_or_else(|| {
        ProbeError(format!(
            "tarama hızı desteklenmiyor: {hz} (125, 250, 500, 1000, 2000, 4000, 8000)"
        ))
    })?;
    plan_options0(
        reply,
        &Options0Change {
            report_rate_hz: Some(hz),
            ..Default::default()
        },
    )
}

pub fn build_set_debounce(reply: &[u8; 64], ms: u8) -> Result<Plan, ProbeError> {
    if ms > 50 {
        return Err(ProbeError(format!("debounce 0..=50 ms olmalı: {ms}")));
    }
    plan_options0(
        reply,
        &Options0Change {
            debounce_ms: Some(ms),
            ..Default::default()
        },
    )
}

/// 212 cevabından hedef kademe listesi ve etkin kademeyi hesaplar: (paket planı, kademeler, etkin).
pub fn build_set_dpi(
    reply: &[u8; 64],
    stage: Option<(usize, u32)>,
    active: Option<u8>,
) -> Result<(Plan, Vec<u32>, u8), ProbeError> {
    if stage.is_none() && active.is_none() {
        return Err(ProbeError(
            "--stage ile --value ya da --active verilmeli".into(),
        ));
    }
    let cur = decode_dpi(reply).map_err(err_text)?;
    let mut stages = cur.stages.clone();
    if let Some((i, v)) = stage {
        let slot = stages.get_mut(i).ok_or_else(|| {
            ProbeError(format!(
                "kademe {i} yok: mevcut kademe sayısı {} (0 tabanlı)",
                cur.stages.len()
            ))
        })?;
        *slot = v;
    }
    let want_active = active.unwrap_or(cur.active);
    let packet = set_options1(
        reply,
        &Options1Change {
            active_stage: active,
            stages: stage.map(|_| stages.clone()),
            ..Default::default()
        },
    )
    .map_err(err_text)?;
    let changed = stages != cur.stages || want_active != cur.active;
    Ok((Plan { packet, changed }, stages, want_active))
}

pub fn build_set_profile(slot: u8, current: u8) -> Result<Plan, ProbeError> {
    if slot > 7 {
        return Err(ProbeError(format!("profil 0..=7 olmalı: {slot}")));
    }
    Ok(Plan {
        packet: set_profile(slot).map_err(err_text)?,
        changed: slot != current,
    })
}

/// `[8..64]` farkı: "aynı" ya da fark eden baytlar.
pub fn diff_report(before: &[u8; 64], after: &[u8; 64]) -> String {
    let diffs: Vec<String> = (8..64)
        .filter(|&i| before[i] != after[i])
        .map(|i| format!("[{i}] {:02X} -> {:02X}", before[i], after[i]))
        .collect();
    if diffs.is_empty() {
        "aynı".to_string()
    } else {
        format!("fark: {}", diffs.join(", "))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteAction {
    /// Ayar zaten istenen değerde: paket gönderilmez.
    NoChange,
    /// `--yaz` yok: paket yalnızca basılır.
    DryRun,
    Send,
}

pub fn decide_write(yaz: bool, changed: bool) -> WriteAction {
    if !changed {
        WriteAction::NoChange
    } else if !yaz {
        WriteAction::DryRun
    } else {
        WriteAction::Send
    }
}

/// `%APPDATA%\ApexPanel` klasörü.
fn app_dir() -> Result<PathBuf, ProbeError> {
    let appdata =
        std::env::var("APPDATA").map_err(|_| ProbeError("APPDATA ortam değişkeni yok".into()))?;
    Ok(PathBuf::from(appdata).join("ApexPanel"))
}

/// `backup-YYYYMMDD-HHMMSS.json` deseni (rakamlar tam 8 + 6 hane).
fn is_backup_name(n: &str) -> bool {
    let Some(mid) = n
        .strip_prefix("backup-")
        .and_then(|r| r.strip_suffix(".json"))
    else {
        return false;
    };
    let Some((d, t)) = mid.split_once('-') else {
        return false;
    };
    d.len() == 8
        && t.len() == 6
        && d.bytes().all(|b| b.is_ascii_digit())
        && t.bytes().all(|b| b.is_ascii_digit())
}

/// Yedek belgesi fareyi geri yüklemeye yeter mi? Kök nesne; `fare` bölümünde (apexprobe alıcıdan
/// röleyle, apexpanel doğrudan yazar) 211 ve `212_p0`/`212_p1` kayıtları 64 baytlık boşluklu hex
/// olmalı; ilk bayt 0xD3 (211) / 0xD4 (212), 212'de ikinci bayt yuva numarası. "GEÇERSİZ:",
/// "YANKISIZ:" ya da "HATA:" önekli kayıtlar çözülemediğinden reddedilir. Eksik olanı söyler.
fn check_backup_doc(doc: &serde_json::Value) -> Result<(), String> {
    let root = doc.as_object().ok_or("kök bir JSON nesnesi değil")?;
    let fare = root
        .get("fare")
        .and_then(|v| v.as_object())
        .ok_or("\"fare\" bölümü yok (fare cevapları alınmamış)")?;
    for (key, first, slot) in [
        ("211", 0xD3u8, None),
        ("212_p0", 0xD4, Some(0u8)),
        ("212_p1", 0xD4, Some(1)),
    ] {
        let v = fare
            .get(key)
            .ok_or_else(|| format!("{key} kaydı eksik"))?
            .as_str()
            .ok_or_else(|| format!("{key} kaydı metin değil"))?;
        let raw = parse_backup_hex(v).ok_or_else(|| {
            format!("{key} kaydı geçersiz (64 baytlık hex değil ya da hata işaretli)")
        })?;
        if raw[0] != first {
            return Err(format!(
                "{key} kaydı yanlış komut yankısı taşıyor (beklenen {first:02X}, gelen {:02X})",
                raw[0]
            ));
        }
        if slot.is_some_and(|s| raw[1] != s) {
            return Err(format!("{key} kaydı yanlış yuvadan"));
        }
    }
    Ok(())
}

/// Boşlukla ayrılmış tam 64 baytlık hex ("D3 00 ..."); aksi halde `None`.
fn parse_backup_hex(s: &str) -> Option<[u8; 64]> {
    let mut out = [0u8; 64];
    let mut n = 0;
    for tok in s.split_whitespace() {
        if tok.len() != 2 {
            return None;
        }
        *out.get_mut(n)? = u8::from_str_radix(tok, 16).ok()?;
        n += 1;
    }
    (n == 64).then_some(out)
}

/// Dosya adı desene uyar, düzenli ve boş değildir; döner: `Ok(())` ya da reddetme nedeni.
fn backup_file_check(
    e: &std::fs::DirEntry,
    extra: &dyn Fn(&serde_json::Value) -> Result<(), String>,
) -> Result<(), String> {
    let path = e.path();
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("dosya değil ya da boş".into());
    }
    let b = std::fs::read(&path).map_err(|e| e.to_string())?;
    let doc: serde_json::Value =
        serde_json::from_slice(&b).map_err(|e| format!("JSON çözülemedi: {e}"))?;
    check_backup_doc(&doc)?;
    extra(&doc)
}

/// Klasörde geçerli bir yedek var mı? Ad `backup-YYYYMMDD-HHMMSS.json` desenine uymalı; dosya
/// (klasör değil) olmalı, boş olmamalı ve içeriği `check_backup_doc` ölçütünü sağlamalı.
pub fn require_backup(dir: &std::path::Path) -> Result<(), ProbeError> {
    require_backup_with(dir, &|_| Ok(()))
}

/// `require_backup` + yedek belgesine ek ölçüt (ör. tuş matrisi kaydı).
pub fn require_backup_with(
    dir: &std::path::Path,
    extra: &dyn Fn(&serde_json::Value) -> Result<(), String>,
) -> Result<(), ProbeError> {
    let mut reasons = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_backup_name(&name) {
                continue;
            }
            match backup_file_check(&e, extra) {
                Ok(()) => return Ok(()),
                Err(why) => reasons.push(format!("{name}: {why}")),
            }
        }
    }
    let detail = if reasons.is_empty() {
        String::new()
    } else {
        format!(" Reddedilen yedekler: {}.", reasons.join("; "))
    };
    Err(ProbeError(format!(
        "yedek yok: {} altında geçerli bir backup-YYYYMMDD-HHMMSS.json bulunamadı (fare 211 ve \
         212 kayıtları gerekli).{detail} Önce `apexprobe backup` çalıştırın, yazma yapılmadı",
        dir.display()
    )))
}

/// 208 cevabını okur. Cevap komut yankısı taşımaz: `InvalidResponse` ham haliyle döner; geçerlilik
/// röle hazır olmasına ve `matrix_plausible`a dayanır.
fn read_matrix(t: &Transport, slot: u8) -> Result<[u8; 64], ProbeError> {
    let r = match t.exchange_mouse(&build_get_keymatrix(slot), SafetyMode::ReadOnly) {
        Ok(r) => r,
        Err(HidError::InvalidResponse { raw, .. }) => *raw,
        Err(e) => return Err(e.into()),
    };
    if !matrix_plausible(&r) {
        return Err(ProbeError(format!(
            "208 cevabı matrise benzemiyor (bayat ya da boş tampon):\n{}",
            hexdump(&r)
        )));
    }
    Ok(r)
}

/// 16 girişi `indeks: kod  ad` satırları olarak biçimler.
pub fn format_matrix(reply: &[u8; 64]) -> String {
    matrix_entries(reply)
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let note = if i < USER_KEYS {
                ""
            } else {
                " (arayüzde yok)"
            };
            format!(
                "  {i:>2}: {}  {}{note}",
                code_to_hex(*c),
                KeyAction::from_bytes(*c)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn cmd_keys(a: &KeysArgs) -> Result<(), ProbeError> {
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    println!("etkin yuva (211 [8]): {}", current_profile(&t)?);
    let slots: Vec<u8> = a.slot.map_or_else(|| vec![0, 1], |s| vec![s]);
    for slot in slots {
        let r = read_matrix(&t, slot)?;
        println!("yuva {slot} (208 [1] = {slot}):\n{}", format_matrix(&r));
        println!("ham:\n{}", hexdump(&r));
    }
    Ok(())
}

/// `set-key` paketini kurar. Yalnızca 1..=4 yazılır (0 sol tık, 5 DPI tuşu, 6..=15 öteki girişler
/// keşif aracından yazılmaz) ve mevcut matriste sol tık 0. girişte durmalıdır.
pub fn plan_set_key(
    before: &[u8; 64],
    slot: u8,
    index: u8,
    code: [u8; 4],
) -> Result<Plan, ProbeError> {
    if !(1..=4).contains(&index) {
        return Err(ProbeError(format!(
            "indeks 1..=4 olmalı (0 sol tık ve 5 DPI tuşu yazılmaz): {index}"
        )));
    }
    let entries = matrix_entries(before);
    if entries[0] != LEFT_CLICK {
        return Err(ProbeError(
            "mevcut matriste 0. giriş sol tık değil: yazma reddedildi".into(),
        ));
    }
    let packet = build_set_key(slot, index, code).map_err(err_text)?;
    Ok(Plan {
        packet,
        changed: entries[usize::from(index)] != code,
    })
}

/// Yazmadan sonra matris: hedef giriş istenen kodda, ÖTEKİ HER GİRİŞ aynı mı.
pub fn verify_set_key(before: &[u8; 64], after: &[u8; 64], index: u8, code: [u8; 4]) -> bool {
    let (b, a) = (matrix_entries(before), matrix_entries(after));
    (0..MATRIX_LEN).all(|i| {
        if i == usize::from(index) {
            a[i] == code
        } else {
            a[i] == b[i]
        }
    })
}

fn cmd_set_key(a: &SetKeyArgs) -> Result<(), ProbeError> {
    if a.flag.yaz {
        let slot = a.slot;
        require_backup_with(&app_dir()?, &|d| check_backup_keymatrix(d, slot))?;
    }
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    // Her iki yuva da yazmadan önce ve sonra okunur: 80 [1]'in nereye yazdığı görülsün.
    let before: Vec<(u8, [u8; 64])> = [0u8, 1]
        .into_iter()
        .map(|s| read_matrix(&t, s).map(|r| (s, r)))
        .collect::<Result<_, _>>()?;
    let target = before
        .iter()
        .find(|(s, _)| *s == a.slot)
        .map(|(_, r)| *r)
        .map_or_else(|| read_matrix(&t, a.slot), Ok)?;
    println!("etkin yuva (211 [8]): {}", current_profile(&t)?);
    for (s, r) in &before {
        println!("yazmadan önce, yuva {s}:\n{}", format_matrix(r));
    }
    let plan = plan_set_key(&target, a.slot, a.index, a.code)?;
    println!("kurulacak paket:\n{}", hexdump(&plan.packet.0));
    if !plan.changed {
        println!("değişiklik yok (aynı değerle geri yazma sınaması)");
    }
    // Keşif amaçlı: değişikliksiz geri yazma da gönderilir (write-same gibi); `--yaz` yoksa yalnızca basılır.
    if decide_write(a.flag.yaz, true) == WriteAction::DryRun {
        println!("--yaz yok: paket gönderilmedi");
        return Ok(());
    }
    send_set(&t, &plan.packet)?;
    sleep(WRITE_SETTLE);
    let mut ok = true;
    for (s, b) in &before {
        let r = read_matrix(&t, *s)?;
        println!("yazdıktan sonra, yuva {s}:\n{}", format_matrix(&r));
        let changed: Vec<usize> = (0..MATRIX_LEN)
            .filter(|&i| matrix_entries(b)[i] != matrix_entries(&r)[i])
            .collect();
        println!("yuva {s}: değişen girişler {changed:?}");
        if *s == a.slot {
            ok &= verify_set_key(b, &r, a.index, a.code);
        } else {
            // Hedef dışı yuva değişmemeli; değiştiyse 80 [1] yok sayılmış (etkin yuvaya yazılmış).
            if !changed.is_empty() {
                println!("UYARI: hedef dışı yuva {s} değişti (80 [1] yok sayılmış olabilir)");
                ok = false;
            }
        }
    }
    if ok {
        println!("doğrulandı");
        Ok(())
    } else {
        Err(ProbeError(
            "DOĞRULANAMADI: geri okunan matris beklenenle uyuşmuyor; özgün değeri geri yazın"
                .into(),
        ))
    }
}

/// Yedekte HEDEF yuvanın tuş matrisi kaydı var mı: yuva 0 `208`, yuva 1 `208_p1`; 64 baytlık hex
/// (apexprobe yedeğinde `YANKISIZ: ` önekli), matrise benzer ve 0. giriş sol tık.
pub fn check_backup_keymatrix(doc: &serde_json::Value, slot: u8) -> Result<(), String> {
    let key = if slot == 0 {
        "208".to_string()
    } else {
        format!("208_p{slot}")
    };
    let v = doc
        .get("fare")
        .and_then(|f| f.get(&key))
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("{key} (yuva {slot} tuş matrisi) kaydı eksik"))?;
    let raw = parse_backup_hex(v.strip_prefix("YANKISIZ:").unwrap_or(v).trim())
        .ok_or_else(|| format!("{key} kaydı geçersiz (64 baytlık hex değil)"))?;
    if !matrix_plausible(&raw) || matrix_entries(&raw)[0] != LEFT_CLICK {
        return Err(format!(
            "{key} kaydı geçerli bir matris değil (0. giriş sol tık olmalı)"
        ));
    }
    Ok(())
}

/// Röle üzerinden okur ve cevabın geçerli olduğunu doğrular.
fn read_mouse(t: &Transport, req: &Packet) -> Result<[u8; 64], ProbeError> {
    let r = t.exchange_mouse(req, SafetyMode::ReadOnly)?;
    if validity(req, &r) != "geçerli" {
        return Err(ProbeError(format!(
            "geçersiz cevap (bayat tampon ya da boş):\n{}",
            hexdump(&r)
        )));
    }
    Ok(r)
}

fn current_profile(t: &Transport) -> Result<u8, ProbeError> {
    let r = read_mouse(t, &build_mouse_request(MOUSE_GET_OPTIONPARAM0, &[])?)?;
    Ok(decode_options0(&r).map_err(err_text)?.profile)
}

/// SET'i `SafetyMode::Write` ile gönderir; ack'i ham basar. `NotReady` hata sayılmaz.
fn send_set(t: &Transport, p: &Packet) -> Result<(), ProbeError> {
    match t.exchange_mouse(p, SafetyMode::Write) {
        Ok(r) => println!("ack:\n{}", hexdump(&r)),
        Err(HidError::NotReady) => println!("ack yok (röle hazır olmadı)"),
        Err(HidError::InvalidResponse { raw, .. }) => {
            println!("ack (ham, komut yankısı yok):\n{}", hexdump(&*raw));
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Ortak yazma akışı: (yedek denetimi) -> GET oku -> SET kur -> bas -> gönder -> bekle -> geri oku.
/// `verify(önce, sonra)` false dönerse hata verir.
fn do_write(
    flag: &WriteFlag,
    t: &Transport,
    get_req: &Packet,
    plan: impl Fn(&[u8; 64]) -> Result<Plan, ProbeError>,
    verify: impl Fn(&[u8; 64], &[u8; 64]) -> bool,
) -> Result<(), ProbeError> {
    let before = read_mouse(t, get_req)?;
    let plan = plan(&before)?;
    println!("kurulacak paket:\n{}", hexdump(&plan.packet.0));
    match decide_write(flag.yaz, plan.changed) {
        WriteAction::NoChange => {
            println!("değişiklik yok: paket gönderilmedi");
            return Ok(());
        }
        WriteAction::DryRun => {
            println!("--yaz yok: paket gönderilmedi");
            return Ok(());
        }
        WriteAction::Send => {}
    }
    send_set(t, &plan.packet)?;
    sleep(WRITE_SETTLE);
    let after = read_mouse(t, get_req)?;
    println!("geri okuma [8..64]: {}", diff_report(&before, &after));
    if verify(&before, &after) {
        println!("doğrulandı");
        Ok(())
    } else {
        Err(ProbeError(
            "DOĞRULANAMADI: geri okunan değer istenenle uyuşmuyor".into(),
        ))
    }
}

/// Yazma komutlarının ortak başlangıcı: `--yaz` varsa yedek denetimi, sonra alıcıyı aç.
fn open_for_write(flag: &WriteFlag) -> Result<Transport, ProbeError> {
    if flag.yaz {
        require_backup(&app_dir()?)?;
    }
    let info = pick_device(DeviceArg::Dongle)?;
    Ok(Transport::open(&info)?)
}

fn cmd_write_same(a: &WriteSameArgs) -> Result<(), ProbeError> {
    if a.profile.is_some() && a.cmd != MOUSE_GET_OPTIONPARAM1 {
        return Err(ProbeError("--profile yalnızca 212 için geçerli".into()));
    }
    let t = open_for_write(&a.flag)?;
    let bytes: Vec<(usize, u8)> = if a.cmd == MOUSE_GET_OPTIONPARAM1 {
        vec![(1, a.profile.map_or_else(|| current_profile(&t), Ok)?)]
    } else {
        Vec::new()
    };
    let get_req = build_mouse_request(a.cmd, &bytes)?;
    let cmd = a.cmd;
    do_write(
        &a.flag,
        &t,
        &get_req,
        |r| build_write_same(cmd, r),
        |b, r| b[8..64] == r[8..64],
    )
}

fn cmd_set_dpi(a: &SetDpiArgs) -> Result<(), ProbeError> {
    let t = open_for_write(&a.flag)?;
    let profile = a.profile.map_or_else(|| current_profile(&t), Ok)?;
    let get_req = build_mouse_request(MOUSE_GET_OPTIONPARAM1, &[(1, profile)])?;
    let stage = a.stage.zip(a.value);
    let want: std::cell::RefCell<Option<(Vec<u32>, u8)>> = std::cell::RefCell::new(None);
    do_write(
        &a.flag,
        &t,
        &get_req,
        |r| {
            let (plan, stages, active) = build_set_dpi(r, stage, a.active)?;
            *want.borrow_mut() = Some((stages, active));
            Ok(plan)
        },
        |_, r| match (decode_dpi(r), want.borrow().as_ref()) {
            (Ok(d), Some((s, act))) => d.stages == *s && d.active == *act,
            _ => false,
        },
    )
}

fn cmd_set_rate(a: &SetRateArgs) -> Result<(), ProbeError> {
    let code = rate_code(a.hz).ok_or_else(|| {
        ProbeError(format!(
            "tarama hızı desteklenmiyor: {} (125, 250, 500, 1000, 2000, 4000, 8000)",
            a.hz
        ))
    })?;
    let t = open_for_write(&a.flag)?;
    let get_req = build_mouse_request(MOUSE_GET_OPTIONPARAM0, &[])?;
    do_write(
        &a.flag,
        &t,
        &get_req,
        |r| build_set_rate(r, a.hz),
        |_, r| decode_options0(r).is_ok_and(|o| o.rate_code == code),
    )
}

fn cmd_set_debounce(a: &SetDebounceArgs) -> Result<(), ProbeError> {
    let t = open_for_write(&a.flag)?;
    let get_req = build_mouse_request(MOUSE_GET_OPTIONPARAM0, &[])?;
    do_write(
        &a.flag,
        &t,
        &get_req,
        |r| build_set_debounce(r, a.ms),
        |_, r| decode_options0(r).is_ok_and(|o| o.debounce_ms == a.ms),
    )
}

/// 133 (GET_PROFILE) cevabı: yankılıysa `[1]`; yankısızsa ham cevabın `[1]`'i (doğrulanmamış).
fn read_profile_133(t: &Transport) -> Result<(u8, [u8; 64]), ProbeError> {
    let req = build_mouse_request(GET_PROFILE, &[])?;
    match t.exchange_mouse(&req, SafetyMode::ReadOnly) {
        Ok(r) => Ok((r[1], r)),
        Err(HidError::InvalidResponse { raw, .. }) => Ok((raw[1], *raw)),
        Err(e) => Err(e.into()),
    }
}

fn cmd_get_profile() -> Result<(), ProbeError> {
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    let (p, raw) = read_profile_133(&t)?;
    println!("cevap:\n{}", hexdump(&raw));
    println!("profil ([1]): {p}");
    Ok(())
}

fn cmd_set_profile(a: &SetProfileArgs) -> Result<(), ProbeError> {
    let t = open_for_write(&a.flag)?;
    let current = current_profile(&t)?;
    let plan = build_set_profile(a.slot, current)?;
    println!("kurulacak paket:\n{}", hexdump(&plan.packet.0));
    match decide_write(a.flag.yaz, plan.changed) {
        WriteAction::NoChange => {
            println!("değişiklik yok (profil zaten {current}): paket gönderilmedi");
            return Ok(());
        }
        WriteAction::DryRun => {
            println!("--yaz yok: paket gönderilmedi");
            return Ok(());
        }
        WriteAction::Send => {}
    }
    send_set(&t, &plan.packet)?;
    sleep(WRITE_SETTLE);
    let (p133, _) = read_profile_133(&t)?;
    let p211 = current_profile(&t)?;
    println!("geri okuma: 133 [1] = {p133}, 211 [8] = {p211}");
    if p133 != a.slot {
        println!("uyarı: 133 [1] istenen profille uyuşmuyor (133 cevap biçimi doğrulanmamış)");
    }
    if p211 == a.slot {
        println!("doğrulandı");
        Ok(())
    } else {
        Err(ProbeError(
            "DOĞRULANAMADI: 211 [8] istenen profile geçmedi".into(),
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Kablolu fare: `wired-check`. Röle yok; istekler `Transport::exchange` ile doğrudan gider.
// Okuma her zaman serbest; yazma yalnızca `--yaz` ile, geçerli yedekle ve üç küçük adımda:
// (a) 83'ü değişikliksiz geri yaz, (b) debounce'u değiştirip özgün değere döndür, (c) 84'ü
// değişikliksiz geri yaz. Her adımdan sonra geri okunur; uyuşmazlıkta özgün değer geri yazılır.
// ---------------------------------------------------------------------------------------------

/// Kablolu farede exchange gecikmesi (uygulamadaki `WIRED_DELAY` ile aynı).
const WIRED_DELAY: Duration = Duration::from_millis(10);
/// Kablolu bağlantıda uygulamanın yazdığı en yüksek tarama hızı; `wired-check` hızı hiç değiştirmez.
const WIRED_MAX_RATE_HZ: u32 = 1000;
/// Debounce sınaması için hedefin üst sınırı (ms).
const WIRED_DEBOUNCE_MAX: u8 = 10;

#[derive(Debug, Args)]
pub struct WiredCheckArgs {
    #[command(flatten)]
    pub flag: WriteFlag,
}

/// `wired-check`in aygıt G/Ç'si: sınama sahte bir aygıtla yapılabilsin diye ayrı.
trait WiredIo {
    /// Okuma (`ReadOnly`); doğrudan alınan ham cevap.
    fn get(&self, p: &Packet) -> Result<[u8; 64], HidError>;
    /// SET (`Write`); cevap (ack) yok sayılır, G/Ç hatası döner.
    fn set(&self, p: &Packet) -> Result<(), HidError>;
}

impl WiredIo for Transport {
    fn get(&self, p: &Packet) -> Result<[u8; 64], HidError> {
        self.exchange(p, SafetyMode::ReadOnly, WIRED_DELAY)
    }

    fn set(&self, p: &Packet) -> Result<(), HidError> {
        self.exchange(p, SafetyMode::Write, WIRED_DELAY).map(|_| ())
    }
}

/// Doğrudan (röle olmadan) alınan cevabı röle akışı gibi komut yankısına göre denetler.
fn echo_checked(p: &Packet, r: [u8; 64]) -> Result<[u8; 64], HidError> {
    if r[0] == p.cmd() {
        Ok(r)
    } else {
        Err(HidError::InvalidResponse {
            expected: p.cmd(),
            got: r[0],
            raw: Box::new(r),
        })
    }
}

/// Fare cevabını `device`a göre alır: alıcıda röleyle, kablolu farede doğrudan.
fn mouse_exchange(
    t: &Transport,
    device: DeviceArg,
    p: &Packet,
    delay: Duration,
) -> Result<[u8; 64], HidError> {
    match device {
        DeviceArg::Dongle => t.exchange_mouse(p, SafetyMode::ReadOnly),
        DeviceArg::Wired => echo_checked(p, t.exchange(p, SafetyMode::ReadOnly, delay)?),
    }
}

/// Debounce sınaması için hedef: özgün değerden farklı ve `WIRED_DEBOUNCE_MAX` ms'yi aşmayan
/// en küçük sapma (altındaysa +1, 10 ve üstündeyse 9).
pub fn debounce_target(orig: u8) -> u8 {
    if orig < WIRED_DEBOUNCE_MAX {
        orig + 1
    } else {
        WIRED_DEBOUNCE_MAX - 1
    }
}

/// Aygıta başka dokunuş yapılmaması gereken hatalar: orijinal sürücü çalışıyor, aygıt G/Ç'si
/// koptu ya da süzgeç reddetti (paket hiç gitmedi). Bu hatalardan sonra geri yazma/okuma yapılmaz.
fn is_fatal_hid(e: &HidError) -> bool {
    matches!(
        e,
        HidError::OriginalDriverRunning
            | HidError::Hid(_)
            | HidError::NotFound
            | HidError::Blocked(_)
    )
}

/// Doğrudan okur ve cevabın geçerli olduğunu doğrular (`read_mouse`un kablolu karşılığı).
fn wired_read(io: &dyn WiredIo, req: &Packet) -> Result<[u8; 64], ProbeError> {
    wired_read_flag(io, req, &mut false)
}

/// `wired_read`; ölümcül bir HID hatasında (`is_fatal_hid`) `fatal` işaretlenir.
fn wired_read_flag(
    io: &dyn WiredIo,
    req: &Packet,
    fatal: &mut bool,
) -> Result<[u8; 64], ProbeError> {
    let r = io.get(req).inspect_err(|e| *fatal |= is_fatal_hid(e))?;
    if validity(req, &r) != "geçerli" {
        return Err(ProbeError(format!(
            "geçersiz cevap (bayat tampon ya da boş):\n{}",
            hexdump(&r)
        )));
    }
    Ok(r)
}

/// 208 (yankısız): yuvanın matrisi; matrise benzemiyorsa hata.
fn wired_read_matrix(io: &dyn WiredIo, slot: u8) -> Result<[u8; 64], ProbeError> {
    let r = io.get(&build_get_keymatrix(slot))?;
    if !matrix_plausible(&r) {
        return Err(ProbeError(format!(
            "208 cevabı (yuva {slot}) matrise benzemiyor (bayat ya da boş tampon):\n{}",
            hexdump(&r)
        )));
    }
    Ok(r)
}

/// Orijinal ayarı geri yazar (değişikliksiz `plan`), bekler, geri okur; `[8..64]` (212 için
/// başlıktaki `[1..7]` de: yuva, etkin kademe, kademe sayısı) özgünle aynı mı. Orijinal sürücü ya da
/// aygıt kopması görülürse okuma yapılmadan hemen `false` döner.
fn wired_restore(
    io: &dyn WiredIo,
    plan: &Plan,
    req: &Packet,
    original: &[u8; 64],
    settle: Duration,
    emit: &mut dyn FnMut(String),
) -> bool {
    emit(format!(
        "özgün değer geri yazılıyor, paket:\n{}",
        hexdump(&plan.packet.0)
    ));
    let sent = io.set(&plan.packet);
    if let Err(e) = &sent {
        if is_fatal_hid(e) {
            emit(format!("geri yazma hatası: {e}"));
            emit("UYARI: özgün değer geri DOĞRULANAMADI; yedekten elle geri yükleyin".to_string());
            return false;
        }
    }
    sleep(settle);
    let read = wired_read(io, req);
    let hdr = if req.cmd() == MOUSE_GET_OPTIONPARAM1 {
        1
    } else {
        7
    };
    let ok = match (&sent, &read) {
        (Ok(()), Ok(after)) => {
            emit(format!(
                "geri okuma [8..64]: {}",
                diff_report(original, after)
            ));
            original[hdr..7] == after[hdr..7] && original[8..64] == after[8..64]
        }
        _ => {
            if let Err(e) = &sent {
                emit(format!("geri yazma hatası: {e}"));
            }
            if let Err(e) = &read {
                emit(format!("geri okuma hatası: {e}"));
            }
            false
        }
    };
    emit(if ok {
        "özgün değer geri yüklendi (doğrulandı)".to_string()
    } else {
        "UYARI: özgün değer geri DOĞRULANAMADI; yedekten elle geri yükleyin".to_string()
    });
    ok
}

/// (b) adımı: debounce'u `target`a yazar ve geri okur; özgün değere dönüş çağıranın işidir.
/// (b) adımının ilerleme durumu.
#[derive(Default)]
struct StepState {
    /// SET gerçekten gönderildi (hata olsa da özgün değer geri yazılır).
    sent: bool,
    /// Orijinal sürücü ya da aygıt kopması görüldü: bundan sonra aygıta dokunulmaz.
    fatal: bool,
}

/// `st.sent` SET'in gerçekten gönderildiğini işaretler (hata olsa da özgün değer geri yazılır);
/// paket hiç gitmediyse (süzgeç/sürücü/aygıt hatası) işaretlenmez. `fatal`, orijinal sürücü ya da
/// aygıt kopması görüldüğünü işaretler: bundan sonra aygıta dokunulmaz.
fn wired_debounce_step(
    io: &dyn WiredIo,
    req: &Packet,
    before: &[u8; 64],
    target: u8,
    settle: Duration,
    st: &mut StepState,
    emit: &mut dyn FnMut(String),
) -> Result<(), ProbeError> {
    let plan = build_set_debounce(before, target)?;
    emit(format!(
        "(b) debounce {} -> {target} ms, paket:\n{}",
        decode_options0(before).map_err(err_text)?.debounce_ms,
        hexdump(&plan.packet.0)
    ));
    match io.set(&plan.packet) {
        Ok(()) => st.sent = true,
        Err(e) if is_fatal_hid(&e) => {
            st.fatal = true;
            return Err(e.into());
        }
        Err(e) => {
            // Zaman aşımı gibi: paket gitmiş olabilir, özgün değer geri yazılır.
            st.sent = true;
            return Err(e.into());
        }
    }
    sleep(settle);
    let after = wired_read_flag(io, req, &mut st.fatal)?;
    emit(format!(
        "geri okuma [8..64]: {}",
        diff_report(before, &after)
    ));
    let (ob, oa) = (
        decode_options0(before).map_err(err_text)?,
        decode_options0(&after).map_err(err_text)?,
    );
    // Yalnızca debounce değişmeli; öteki alanlar (hız, uyku, kaldırma, ...) aynı kalmalı.
    let want = apex_proto::MouseOptions {
        debounce_ms: target,
        ..ob
    };
    if oa == want {
        emit("debounce değişimi doğrulandı".to_string());
        Ok(())
    } else {
        Err(ProbeError(format!(
            "DOĞRULANAMADI: debounce {target} ms beklenirken geri okunan: {oa:?}"
        )))
    }
}

/// `wired-check` gövdesi. `yaz` kapalıyken yalnızca okur ve basar. Çıktı `emit` ile satır satır
/// verilir (aygıt takılırsa o ana dek yazılanlar görünsün).
fn wired_check(
    io: &dyn WiredIo,
    yaz: bool,
    settle: Duration,
    emit: &mut dyn FnMut(String),
) -> Result<(), ProbeError> {
    // --- okuma ---
    let req211 = build_mouse_request(MOUSE_GET_OPTIONPARAM0, &[])?;
    let r211 = wired_read(io, &req211)?;
    let o = decode_options0(&r211).map_err(err_text)?;
    emit(format!("211 (OPTIONPARAM0):\n{}\n{o:?}", hexdump(&r211)));
    if o.report_rate_hz > WIRED_MAX_RATE_HZ {
        emit(format!(
            "not: tarama hızı {} Hz; kablolu hız {WIRED_MAX_RATE_HZ} Hz üstünde yazılmaz \
             (aşağıdaki adımlar hızı değiştirmez)",
            o.report_rate_hz
        ));
    }
    for slot in [0u8, 1] {
        let req = build_mouse_request(MOUSE_GET_OPTIONPARAM1, &[(1, slot)])?;
        let r = wired_read(io, &req)?;
        let d = decode_dpi(&r).map_err(err_text)?;
        emit(format!(
            "212 yuva {slot} (OPTIONPARAM1):\n{}\nDPI: etkin kademe {} (0 tabanlı), \
             üst sınır {}, kademeler {:?}",
            hexdump(&r),
            d.active,
            d.max_stages,
            d.stages
        ));
    }
    for slot in [0u8, 1] {
        let r = wired_read_matrix(io, slot)?;
        emit(format!(
            "208 yuva {slot} (KEYMATRIX):\n{}\n{}",
            hexdump(&r),
            format_matrix(&r)
        ));
    }
    emit(format!("etkin yuva (211 [8]): {}", o.profile));
    if !yaz {
        emit("--yaz yok: paket gönderilmedi".to_string());
        return Ok(());
    }

    // --- (a) 83'ü değişikliksiz geri yaz ---
    let same0 = build_write_same(MOUSE_GET_OPTIONPARAM0, &r211)?;
    emit(format!(
        "(a) 83 değişikliksiz geri yazma, paket:\n{}",
        hexdump(&same0.packet.0)
    ));
    io.set(&same0.packet)?;
    sleep(settle);
    let after_a = wired_read(io, &req211)?;
    emit(format!(
        "geri okuma [8..64]: {}",
        diff_report(&r211, &after_a)
    ));
    if r211[8..64] != after_a[8..64] {
        let restored = wired_restore(io, &same0, &req211, &r211, settle, emit);
        return Err(ProbeError(format!(
            "(a) DOĞRULANAMADI: 83 değişikliksiz yazımdan sonra 211 değişti; özgün değer {}",
            if restored {
                "geri yazıldı"
            } else {
                "geri DOĞRULANAMADI"
            }
        )));
    }
    emit("(a) doğrulandı".to_string());

    // --- (b) debounce'u değiştir, özgün değere döndür ---
    let target = debounce_target(o.debounce_ms);
    let mut st = StepState::default();
    let res_b = wired_debounce_step(io, &req211, &r211, target, settle, &mut st, emit);
    let (sent, fatal) = (st.sent, st.fatal);
    if fatal {
        // Orijinal sürücü ya da aygıt kopması: geri yazma/okuma yapılmaz.
        let e = res_b.err().map_or(String::new(), |e| e.to_string());
        return Err(ProbeError(if sent {
            format!(
                "(b) aygıt erişimi kesildi; debounce özgün değere ({} ms) geri yazılamadı, \
                 yedekten geri yükleyin ({e})",
                o.debounce_ms
            )
        } else {
            format!("(b) aygıt erişimi kesildi, paket gönderilmedi ({e})")
        }));
    }
    if sent {
        let restored = wired_restore(io, &same0, &req211, &r211, settle, emit);
        if !restored {
            return Err(ProbeError(format!(
                "(b) özgün debounce ({} ms) geri DOĞRULANAMADI: yedekten geri yükleyin{}",
                o.debounce_ms,
                res_b.err().map_or(String::new(), |e| format!(" ({e})"))
            )));
        }
    }
    res_b?;
    emit("(b) doğrulandı, özgün debounce geri yüklendi".to_string());

    // --- (c) 84'ü (etkin yuvanın DPI'ı) değişikliksiz geri yaz ---
    let req212 = build_mouse_request(MOUSE_GET_OPTIONPARAM1, &[(1, o.profile)])?;
    let r212 = wired_read(io, &req212)?;
    decode_dpi(&r212).map_err(err_text)?;
    let same1 = build_write_same(MOUSE_GET_OPTIONPARAM1, &r212)?;
    emit(format!(
        "(c) 84 değişikliksiz geri yazma (yuva {}), paket:\n{}",
        o.profile,
        hexdump(&same1.packet.0)
    ));
    io.set(&same1.packet)?;
    sleep(settle);
    let after_c = wired_read(io, &req212)?;
    emit(format!(
        "geri okuma [8..64]: {}",
        diff_report(&r212, &after_c)
    ));
    // 212 başlığı da (yuva [1], etkin kademe [2], kademe sayısı [3]) değişmemeli.
    if r212[1..7] != after_c[1..7] || r212[8..64] != after_c[8..64] {
        let restored = wired_restore(io, &same1, &req212, &r212, settle, emit);
        return Err(ProbeError(format!(
            "(c) DOĞRULANAMADI: 84 değişikliksiz yazımdan sonra 212 değişti; özgün değer {}",
            if restored {
                "geri yazıldı"
            } else {
                "geri DOĞRULANAMADI"
            }
        )));
    }
    emit("(c) doğrulandı".to_string());
    emit(
        "wired-check: tüm adımlar doğrulandı. Uygulamada kablolu yazmayı açmak için config.toml'a \
         `wired-write = true` ekleyin (uygulamayı yeniden başlatın). Not: tuş matrisi yazımı (80) \
         bu sınamada yok; kabloluda tuş atamaları bayrak açıkken de yazılmaz"
            .to_string(),
    );
    Ok(())
}

fn cmd_wired_check(a: &WiredCheckArgs) -> Result<(), ProbeError> {
    if a.flag.yaz {
        // Yedek yoksa aygıt hiç açılmaz.
        require_backup(&app_dir()?)?;
    }
    let info = pick_device(DeviceArg::Wired)?;
    // Orijinal sürücü çalışıyorsa `open` hata verir ve aygıta hiçbir şey gönderilmez.
    let t = Transport::open(&info)?;
    wired_check(&t, a.flag.yaz, WRITE_SETTLE, &mut |s| println!("{s}"))
}

// ---------------------------------------------------------------------------------------------
// Stand ekranı: `screen-test` ve `clock`. Paketler alıcının KENDİSİNE gider (röle yok); kablolu
// farede ekran yoktur, bu yüzden aygıt her zaman alıcıdır. `--yaz` olmadan yalnızca kurulacak
// paketler basılır; aygıt hiç açılmaz.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct ScreenTestArgs {
    /// Ekran katmanı (1..=5)
    #[arg(long = "katman", default_value_t = 5, value_parser = parse_katman)]
    pub katman: u8,
    /// Veri paketleri arasındaki bekleme (ms). Alıcı hızlı gelen paketi kaçırıyorsa artırın.
    #[arg(long, default_value_t = CHUNK_GAP_MS, value_parser = clap::value_parser!(u64).range(1..=100))]
    pub bekle: u64,
    /// Her veri paketinden sonra cihazdan cevap oku (akış denetimi sınaması).
    #[arg(long)]
    pub oku: bool,
    #[command(flatten)]
    pub flag: WriteFlag,
}

#[derive(Debug, Args)]
pub struct ClockArgs {
    #[command(flatten)]
    pub flag: WriteFlag,
}

fn parse_katman(s: &str) -> Result<u8, String> {
    let n = parse_u8(s)?;
    if (1..=5).contains(&n) {
        Ok(n)
    } else {
        Err(format!("katman 1..=5 olmalı: {n}"))
    }
}

/// Orijinal sürücü çalışıyorsa hiçbir şey göndermeden reddeder (Türkçe ileti).
fn refuse_if_driver_running() -> Result<(), ProbeError> {
    if apex_hid::guard::original_driver_running() {
        return Err(ProbeError(
            "orijinal AJAZZ sürücüsü çalışıyor; önce kapatın (paket gönderilmedi)".into(),
        ));
    }
    Ok(())
}

fn fill_rect(rgb: &mut [u8], left: usize, top: usize, right: usize, bottom: usize, color: [u8; 3]) {
    let w = usize::from(SCREEN_W);
    for y in top..bottom {
        for x in left..right {
            let i = (y * w + x) * 3;
            rgb[i..i + 3].copy_from_slice(&color);
        }
    }
}

/// 128×128 RGB888 sınama deseni: koyu mavi arka plan; 16×16 köşe blokları (sol üst kırmızı,
/// sağ üst yeşil, sol alt mavi, sağ alt beyaz) ve üst blokların hemen altında 4 px'lik
/// sarı yatay çubuk.
pub fn build_test_pattern() -> Vec<u8> {
    const DARK_BLUE: [u8; 3] = [0, 0, 128];
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];
    const YELLOW: [u8; 3] = [255, 255, 0];
    const BLOCK: usize = 16;
    let (w, h) = (usize::from(SCREEN_W), usize::from(SCREEN_H));
    let mut rgb = vec![0u8; w * h * 3];
    fill_rect(&mut rgb, 0, 0, w, h, DARK_BLUE);
    // Köşe blokları.
    fill_rect(&mut rgb, 0, 0, BLOCK, BLOCK, RED);
    fill_rect(&mut rgb, w - BLOCK, 0, w, BLOCK, GREEN);
    fill_rect(&mut rgb, 0, h - BLOCK, BLOCK, h, BLUE);
    fill_rect(&mut rgb, w - BLOCK, h - BLOCK, w, h, WHITE);
    // Üst blokların hemen altındaki 4 px sarı çubuk (`y` 16..20, tam genişlik).
    fill_rect(&mut rgb, 0, BLOCK, w, BLOCK + 4, YELLOW);
    rgb
}

/// Sınama deseni için (hazırlık paketi 165, veri paketleri 37) kurar; katman 1'den 5'e
/// `FrameHeader.index = katman - 1`, `count = 1`, `delay_ms = 0`.
pub fn build_screen_test(katman: u8) -> Result<(Packet, Vec<Packet>), ProbeError> {
    if !(1..=5).contains(&katman) {
        return Err(ProbeError(format!("katman 1..=5 olmalı: {katman}")));
    }
    let rgb = build_test_pattern();
    let rect: Rect = content_rect(&rgb);
    let header = FrameHeader {
        index: katman - 1,
        count: 1,
        delay_ms: 0,
        rect,
    };
    let prepare = prepare_packet(&header).map_err(err_text)?;
    let data = encode_pixels(&rgb, rect);
    let packets = data_packets(&header, &data).map_err(err_text)?;
    Ok((prepare, packets))
}

fn cmd_screen_test(a: &ScreenTestArgs) -> Result<(), ProbeError> {
    let (prepare, packets) = build_screen_test(a.katman)?;
    if !a.flag.yaz {
        println!(
            "katman {}: {} veri paketi + 1 hazırlık paketi (toplam {} paket) gönderilirdi",
            a.katman,
            packets.len(),
            packets.len() + 1
        );
        println!("ilk paket (hazırlık, 165):\n{}", hexdump(&prepare.0));
        if let Some(first) = packets.first() {
            println!("ilk veri paketi (37):\n{}", hexdump(&first.0));
        }
        println!("--yaz yok: paket gönderilmedi");
        return Ok(());
    }
    // Önce sürücü denetimi: sürücü açıksa aygıt hiç açılmaz, hiçbir paket gitmez.
    refuse_if_driver_running()?;
    require_dongle(DeviceArg::Dongle)?;
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    send_screen(&t, &prepare, &packets, a.bekle, a.oku)?;
    println!(
        "katman {} sınama deseni gönderildi ({} veri paketi, paket arası {} ms)",
        a.katman,
        packets.len(),
        a.bekle
    );
    Ok(())
}

/// 165 hazırlığı ve 37 paketlerini gönderir; veri paketlerinin süresini döner.
fn send_screen(
    t: &Transport,
    prepare: &Packet,
    packets: &[Packet],
    bekle: u64,
    oku: bool,
) -> Result<Duration, ProbeError> {
    // 165: en çok 3 kez; hazır değilse 100 ms arayla yeniden dene, hiçbiri hazır değilse
    // veri göndermeden vazgeç.
    let mut ready = false;
    for attempt in 1..=3u32 {
        refuse_if_driver_running()?;
        let resp = t.exchange(prepare, SafetyMode::Write, Duration::from_millis(100))?;
        if prepare_ready(&resp) {
            ready = true;
            break;
        }
        if attempt < 3 {
            sleep(Duration::from_millis(100));
        }
    }
    if !ready {
        return Err(ProbeError(
            "stand ekranı 3 hazırlık denemesinde hazır olmadı; veri paketi gönderilmedi".into(),
        ));
    }
    sleep(Duration::from_millis(100));
    // 37: paketler `bekle` ms arayla; orijinal sürücü her 64 pakette yeniden denetlenir.
    let basla = std::time::Instant::now();
    // `--oku`: görülen farklı cevap başlangıçları ve sayıları.
    let mut cevaplar: std::collections::BTreeMap<[u8; 8], usize> = Default::default();
    for (i, p) in packets.iter().enumerate() {
        if i % 64 == 0 {
            refuse_if_driver_running()?;
        }
        sleep(Duration::from_millis(bekle));
        if oku {
            let r = t.exchange(p, SafetyMode::Write, Duration::ZERO)?;
            let mut bas = [0u8; 8];
            bas.copy_from_slice(&r[..8]);
            *cevaplar.entry(bas).or_default() += 1;
        } else {
            t.send_only(p, SafetyMode::Write)?;
        }
    }
    let sure = basla.elapsed();
    println!(
        "veri süresi {:.2} sn, paket başına {:.2} ms",
        sure.as_secs_f64(),
        sure.as_secs_f64() * 1000.0 / packets.len() as f64
    );
    for (bas, adet) in cevaplar.iter().take(8) {
        println!("cevap {bas:02X?}: {adet} kez");
    }
    if cevaplar.len() > 8 {
        println!("... toplam {} farklı cevap", cevaplar.len());
    }
    sleep(Duration::from_millis(500));
    Ok(sure)
}

#[derive(Debug, Args)]
pub struct ScreenTuneArgs {
    /// Ekran katmanı (1..=5)
    #[arg(long = "katman", default_value_t = 5, value_parser = parse_katman)]
    pub katman: u8,
    #[command(flatten)]
    pub flag: WriteFlag,
}

/// 1 ms'de görüntü bozuk, 10 ms'de düzgün (cihazda görüldü): arama bu aralıkta.
const TUNE_BAD_MS: u64 = 1;
const TUNE_GOOD_MS: u64 = 10;

/// İkiye bölme: bilinen bozuk ve bilinen düzgün arasındaki sıradaki deneme.
fn next_gap(bozuk: u64, duzgun: u64) -> Option<u64> {
    (duzgun > bozuk + 1).then_some((bozuk + duzgun) / 2)
}

/// Sınama deseni + ortada deneme sayısı kadar beyaz kare: eski görüntü yeni sanılmasın.
fn build_tune_pattern(deneme: usize) -> Vec<u8> {
    let mut rgb = build_test_pattern();
    for i in 0..deneme.min(8) {
        let x = 16 + i * 12;
        fill_rect(&mut rgb, x, 60, x + 8, 68, [255, 255, 255]);
    }
    rgb
}

fn ask_good(soru: &str) -> Result<bool, ProbeError> {
    loop {
        println!("{soru}");
        let mut satir = String::new();
        if std::io::stdin().read_line(&mut satir)? == 0 {
            return Err(ProbeError("girdi kapandı; ayar yarıda kaldı".into()));
        }
        match satir.trim().to_lowercase().as_str() {
            "e" => return Ok(true),
            "h" => return Ok(false),
            _ => println!("yalnızca e (düzgün) ya da h (dağınık) yazın"),
        }
    }
}

fn cmd_screen_tune(a: &ScreenTuneArgs) -> Result<(), ProbeError> {
    if !a.flag.yaz {
        println!(
            "en çok 4 sınama deseni gönderilir (katman {}), her birinden sonra sorulur",
            a.katman
        );
        println!("--yaz yok: paket gönderilmedi");
        return Ok(());
    }
    refuse_if_driver_running()?;
    require_dongle(DeviceArg::Dongle)?;
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    let kayit = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screen-tune.txt");
    let mut satirlar = String::new();
    let (mut bozuk, mut duzgun) = (TUNE_BAD_MS, TUNE_GOOD_MS);
    let mut deneme = 0;
    while let Some(bekle) = next_gap(bozuk, duzgun) {
        deneme += 1;
        let rgb = build_tune_pattern(deneme);
        let rect = content_rect(&rgb);
        let header = FrameHeader {
            index: a.katman - 1,
            count: 1,
            delay_ms: 0,
            rect,
        };
        let prepare = prepare_packet(&header).map_err(err_text)?;
        let packets = data_packets(&header, &encode_pixels(&rgb, rect)).map_err(err_text)?;
        println!("\nDeneme {deneme}: paket arası {bekle} ms gönderiliyor...");
        let sure = send_screen(&t, &prepare, &packets, bekle, false)?;
        let iyi = ask_good(&format!(
            "Ekranda ortada {deneme} beyaz kare ve düzgün desen var mı? e = düzgün, h = dağınık (sonra Enter)"
        ))?;
        let _ = writeln!(
            satirlar,
            "bekle={bekle}ms sure={:.2}sn sonuc={}",
            sure.as_secs_f64(),
            if iyi { "duzgun" } else { "daginik" }
        );
        std::fs::write(&kayit, &satirlar)?;
        if iyi {
            duzgun = bekle;
        } else {
            bozuk = bekle;
        }
    }
    let _ = writeln!(satirlar, "en_kucuk_duzgun={duzgun}ms");
    std::fs::write(&kayit, &satirlar)?;
    println!("\nBitti: en küçük düzgün bekleme {duzgun} ms. Sonuç dosyaya yazıldı.");
    Ok(())
}

/// Yerel saat (`ClockTime`): Windows'ta `GetLocalTime`, öteki sistemlerde `chrono::Local`.
#[cfg(windows)]
fn local_clock_time() -> ClockTime {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME düz veri; sıfır geçerli başlangıçtır ve GetLocalTime onu doldurur.
    let t: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let u8_of = |v: u16| u8::try_from(v).unwrap_or_default();
    ClockTime {
        year: t.wYear,
        month: u8_of(t.wMonth),
        day: u8_of(t.wDay),
        hour: u8_of(t.wHour),
        minute: u8_of(t.wMinute),
        second: u8_of(t.wSecond),
    }
}

/// Yerel saat (`ClockTime`): Windows dışı yedek; `chrono::Local` zaten bağımlılıkta var.
#[cfg(not(windows))]
fn local_clock_time() -> ClockTime {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    ClockTime {
        year: u16::try_from(now.year()).unwrap_or_default(),
        month: now.month() as u8,
        day: now.day() as u8,
        hour: now.hour() as u8,
        minute: now.minute() as u8,
        second: now.second() as u8,
    }
}

#[derive(Debug, Args)]
pub struct ScreenEraseArgs {
    #[command(flatten)]
    pub flag: WriteFlag,
}

fn cmd_screen_erase(a: &ScreenEraseArgs) -> Result<(), ProbeError> {
    let packet = erase_packet();
    if !a.flag.yaz {
        println!("standdaki TÜM resim ve GIF'ler silinirdi: 1 paket (172)");
        println!("paket:\n{}", hexdump(&packet.0));
        println!("--yaz yok: paket gönderilmedi");
        return Ok(());
    }
    refuse_if_driver_running()?;
    require_dongle(DeviceArg::Dongle)?;
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    // Sürücü arada açılmış olabilir; göndermeden hemen önce bir kez daha denetle.
    refuse_if_driver_running()?;
    let resp = t.erase_screen(&packet, SafetyMode::Write, Duration::from_millis(150))?;
    println!("cevap:\n{}", hexdump(&resp));
    if erase_ok(&resp) {
        println!("BAŞARILI: silme yaklaşık 55 sn sürer; bu sürede standa dokunmayın");
        Ok(())
    } else {
        Err(ProbeError(
            "BAŞARISIZ: beklenen cevap AC AA AA 55 55".into(),
        ))
    }
}

fn cmd_clock(a: &ClockArgs) -> Result<(), ProbeError> {
    let time = local_clock_time();
    let packet = clock_packet(&time).map_err(err_text)?;
    let label = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.year, time.month, time.day, time.hour, time.minute, time.second
    );
    if !a.flag.yaz {
        println!("yerel saat {label} gönderilirdi: 1 paket");
        println!("ilk paket:\n{}", hexdump(&packet.0));
        println!("--yaz yok: paket gönderilmedi");
        return Ok(());
    }
    refuse_if_driver_running()?;
    require_dongle(DeviceArg::Dongle)?;
    let info = pick_device(DeviceArg::Dongle)?;
    let t = Transport::open(&info)?;
    // Sürücü arada açılmış olabilir; göndermeden hemen önce bir kez daha denetle.
    refuse_if_driver_running()?;
    t.send_only(&packet, SafetyMode::Write)?;
    println!("yerel saat {label} gönderildi");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_parses() {
        let c = Cli::try_parse_from(["apexprobe", "get", "211", "--pos", "bit7", "--algo", "inv"])
            .unwrap();
        let Command::Get(a) = c.command else { panic!() };
        assert_eq!(a.cmd, 211);
        assert_eq!(a.common.pos, PosArg::Bit7);
        assert_eq!(a.common.algo, AlgoArg::Inv);
        assert_eq!(a.common.device, DeviceArg::Dongle);
        assert_eq!(a.common.delay_ms, 10);
        let c = Cli::try_parse_from(["apexprobe", "get", "0xD3", "--byte", "1=0x05"]).unwrap();
        let Command::Get(a) = c.command else { panic!() };
        assert_eq!((a.cmd, a.bytes), (0xD3, vec![(1, 5)]));
    }

    #[test]
    fn get_blocked_command_rejected_before_send() {
        let c = Cli::try_parse_from(["apexprobe", "get", "44"]).unwrap();
        let Command::Get(a) = c.command else { panic!() };
        let e = build_get(&a).unwrap_err();
        assert!(e.0.contains("yasak komut"), "{e}");
    }

    #[test]
    fn dongle_range_commands_rejected_before_send() {
        for cmd in ["0xF6", "246", "0xFE", "0xF0", "0xFF"] {
            let c = Cli::try_parse_from(["apexprobe", "get", cmd]).unwrap();
            let Command::Get(a) = c.command else { panic!() };
            assert!(
                build_get(&a).unwrap_err().0.contains("yasak komut"),
                "{cmd}"
            );
            assert!(build_mouse_request(a.cmd, &[]).is_err(), "{cmd}");
        }
    }

    #[test]
    fn relay_commands_require_dongle() {
        assert!(require_dongle(DeviceArg::Dongle).is_ok());
        let e = require_dongle(DeviceArg::Wired).unwrap_err();
        assert!(e.0.contains("kablolu"), "{e}");
        let c = Cli::try_parse_from(["apexprobe", "mget", "212", "--device", "wired"]).unwrap();
        let Command::Mget(a) = c.command else {
            panic!()
        };
        assert!(cmd_mget(&a).unwrap_err().0.contains("kablolu"));
        let c = Cli::try_parse_from(["apexprobe", "status", "--device", "wired"]).unwrap();
        let Command::Status(a) = c.command else {
            panic!()
        };
        assert!(cmd_status(&a).unwrap_err().0.contains("kablolu"));
    }

    #[test]
    fn invalid_mouse_reply_is_no_echo_only_for_208_209() {
        let mut raw = [0u8; 64];
        raw[..4].copy_from_slice(&[0x01, 0x00, 0xF0, 0x00]);
        let err = |exp: u8| HidError::InvalidResponse {
            expected: exp,
            got: raw[0],
            raw: Box::new(raw),
        };
        assert!(matches!(mouse_fail(err(208)), ProbeFail::NoEcho(_)));
        assert!(matches!(mouse_fail(err(209)), ProbeFail::NoEcho(_)));
        let f = mouse_fail(err(133));
        assert!(matches!(f, ProbeFail::Invalid(_)));
        let probes = [Probe {
            key: "133".into(),
            name: String::new(),
            value: 133,
            request: Some(Packet::new(133)),
            result: Err(f),
        }];
        let (m, n) = backup_answers(&probes);
        assert_eq!(n, 0);
        assert!(m["133"]
            .as_str()
            .unwrap()
            .starts_with("GEÇERSİZ: 01 00 F0 00"));
    }

    #[test]
    fn profile_mismatch_on_212_is_invalid() {
        let mut req = Packet::new(MOUSE_GET_OPTIONPARAM1);
        req.0[1] = 1;
        let mut r = [0u8; 64];
        r[0] = MOUSE_GET_OPTIONPARAM1;
        r[1] = 0;
        r[3] = 8;
        assert_ne!(validity(&req, &r), "geçerli");
        r[1] = 1;
        assert_eq!(validity(&req, &r), "geçerli");
    }

    #[test]
    fn byte_index_out_of_range_rejected() {
        let c = Cli::try_parse_from(["apexprobe", "get", "211", "--byte", "70=1"]).unwrap();
        let Command::Get(a) = c.command else { panic!() };
        assert!(build_get(&a).is_err());
        let c = Cli::try_parse_from(["apexprobe", "get", "211", "--byte", "0=1"]).unwrap();
        let Command::Get(a) = c.command else { panic!() };
        assert!(build_get(&a).is_err());
    }

    #[test]
    fn backup_marks_invalid_responses() {
        let probe = |value: u8, head: &[u8]| {
            let mut r = [0u8; 64];
            r[..head.len()].copy_from_slice(head);
            Probe {
                key: value.to_string(),
                name: String::new(),
                value,
                request: Some(Packet::new(value)),
                result: Ok(r),
            }
        };
        let probes = [
            probe(165, &[0xA5, 0x01]),
            probe(128, &[0xAA, 0x55, 0x01]),
            probe(253, &[0xAA, 0x55, 0x01]),
        ];
        let (m, n) = backup_answers(&probes);
        assert_eq!(n, 2);
        assert!(m["165"].as_str().unwrap().starts_with("A5 01"));
        assert!(m["128"].as_str().unwrap().starts_with("GEÇERSİZ: AA 55"));
        assert!(m["253"].as_str().unwrap().starts_with("AA 55"));
    }

    #[test]
    fn mget_parses_and_builds_bit7_request() {
        let c = Cli::try_parse_from(["apexprobe", "mget", "212", "--byte", "1=1"]).unwrap();
        let Command::Mget(a) = c.command else {
            panic!()
        };
        assert_eq!((a.cmd, a.device), (212, DeviceArg::Dongle));
        let p = build_mouse_request(a.cmd, &a.bytes).unwrap();
        assert_eq!((p.0[0], p.0[1]), (212, 1));
        assert_eq!(p.0[7], 0xFF - (212 + 1));
        // Yasak ve SET komutları G/Ç'den önce reddedilir.
        assert!(build_mouse_request(44, &[]).is_err());
        assert!(build_mouse_request(84, &[]).is_err());
    }

    #[test]
    fn backup_marks_errors_and_no_echo() {
        let mut r = [0u8; 64];
        r[..4].copy_from_slice(&[0x01, 0x00, 0xF0, 0x00]);
        let mk = |key: &str, value: u8, result| Probe {
            key: key.into(),
            name: String::new(),
            value,
            request: Some(Packet::new(value)),
            result,
        };
        let probes = [
            mk("1", 1, Err(ProbeFail::Other("TIMEOUT".into()))),
            mk("208", 208, Err(ProbeFail::NoEcho(r))),
        ];
        let (m, n) = backup_answers(&probes);
        assert_eq!(n, 0);
        assert_eq!(m["1"].as_str().unwrap(), "HATA: TIMEOUT");
        assert!(m["208"]
            .as_str()
            .unwrap()
            .starts_with("YANKISIZ: 01 00 F0 00"));
    }

    #[test]
    fn mouse_items_split_profile_for_212() {
        let items = mouse_items();
        let keys: Vec<&str> = items.iter().map(|i| i.0.as_str()).collect();
        assert!(keys.contains(&"212_p0") && keys.contains(&"212_p1"));
        assert!(!keys.contains(&"212"));
        let p1 = items.iter().find(|i| i.0 == "212_p1").unwrap();
        assert_eq!(p1.3, vec![(1, 1)]);
        // 212 ve 208 yuva başına ikişer kayıt.
        assert_eq!(items.len(), MOUSE_READ_COMMANDS.len() + 2);
        assert!(keys.contains(&"208") && keys.contains(&"208_p1"));
        let k1 = items.iter().find(|i| i.0 == "208_p1").unwrap();
        assert_eq!((k1.2, k1.3.clone()), (208, vec![(1, 1)]));
        let k0 = items.iter().find(|i| i.0 == "208").unwrap();
        assert!(k0.3.is_empty());
    }

    #[test]
    fn status_parses() {
        let c = Cli::try_parse_from(["apexprobe", "status"]).unwrap();
        assert!(matches!(c.command, Command::Status(_)));
    }

    #[test]
    fn hexdump_format() {
        let d = hexdump(&[0xAB; 64]);
        let lines: Vec<_> = d.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("10: AB AB"));
        assert!(lines[3].starts_with("30:"));
    }

    fn reply_211() -> [u8; 64] {
        let mut r = [0u8; 64];
        r[..12].copy_from_slice(&[0xD3, 0, 0, 0, 0, 0, 0, 0x2C, 0x00, 0x82, 0x04, 0x00]);
        r[12] = 0x04;
        r[14] = 0x0C;
        r[15] = 1;
        r[16] = 1;
        r[40] = 0x14;
        r[44..46].copy_from_slice(&[0x2C, 0x01]);
        r[50] = 100;
        r[51] = 100;
        r[53] = 1;
        r
    }

    fn reply_212() -> [u8; 64] {
        let mut r = [0u8; 64];
        r[..8].copy_from_slice(&[0xD4, 0, 1, 8, 0, 0, 0, 0x2B]);
        for (i, v) in [400u16, 800, 1200, 1600, 2400, 3200].iter().enumerate() {
            r[8 + 2 * i..10 + 2 * i].copy_from_slice(&v.to_le_bytes());
            r[24 + 2 * i..26 + 2 * i].copy_from_slice(&v.to_le_bytes());
        }
        r[40..64].fill(0x55);
        r
    }

    #[test]
    fn write_commands_parse_and_yaz_defaults_off() {
        let c = Cli::try_parse_from(["apexprobe", "write-same", "212", "--profile", "1"]).unwrap();
        let Command::WriteSame(a) = c.command else {
            panic!()
        };
        assert_eq!((a.cmd, a.profile, a.flag.yaz), (212, Some(1), false));
        assert!(Cli::try_parse_from(["apexprobe", "write-same", "133"]).is_err());
        let c = Cli::try_parse_from([
            "apexprobe",
            "set-dpi",
            "--stage",
            "1",
            "--value",
            "1000",
            "--yaz",
        ])
        .unwrap();
        let Command::SetDpi(a) = c.command else {
            panic!()
        };
        assert_eq!((a.stage, a.value, a.flag.yaz), (Some(1), Some(1000), true));
        assert!(Cli::try_parse_from(["apexprobe", "set-dpi", "--stage", "1"]).is_err());
        let c = Cli::try_parse_from(["apexprobe", "set-rate", "1000"]).unwrap();
        let Command::SetRate(a) = c.command else {
            panic!()
        };
        assert!(!a.flag.yaz);
        assert!(matches!(
            Cli::try_parse_from(["apexprobe", "get-profile"])
                .unwrap()
                .command,
            Command::GetProfile
        ));
    }

    #[test]
    fn decide_write_never_sends_without_yaz() {
        assert_eq!(decide_write(false, true), WriteAction::DryRun);
        assert_eq!(decide_write(true, true), WriteAction::Send);
        assert_eq!(decide_write(true, false), WriteAction::NoChange);
        assert_eq!(decide_write(false, false), WriteAction::NoChange);
    }

    #[test]
    fn backup_required_for_writes() {
        let dir = std::env::temp_dir().join(format!("apexprobe-yedek-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Klasör yok.
        assert!(require_backup(&dir).unwrap_err().0.contains("yedek yok"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), "x").unwrap();
        std::fs::write(dir.join("backup-20261213-101010.txt"), "{}").unwrap();
        // Desene uymayan ad.
        std::fs::write(dir.join("backup-x.json"), "{}").unwrap();
        std::fs::write(dir.join("backup-2026121-101010.json"), "{}").unwrap();
        // Klasör (adı desene uyuyor).
        std::fs::create_dir(dir.join("backup-20261213-101011.json")).unwrap();
        // Boş dosya ve bozuk JSON.
        std::fs::write(dir.join("backup-20261213-101012.json"), "").unwrap();
        std::fs::write(dir.join("backup-20261213-101013.json"), "{bozuk").unwrap();
        assert!(require_backup(&dir).is_err());
        // Biçimi doğru ama içeriği boş JSON artık yetmez.
        std::fs::write(dir.join("backup-20261213-101014.json"), "{}").unwrap();
        assert!(require_backup(&dir).is_err());
        std::fs::write(
            dir.join("backup-20261213-101015.json"),
            sample_backup("apexprobe"),
        )
        .unwrap();
        assert!(require_backup(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn rec(first: u8, second: u8) -> String {
        let mut b = [0u8; 64];
        b[0] = first;
        b[1] = second;
        b[7] = 0x2C;
        hex_flat(&b)
    }

    /// Gerçek yedeklerdeki biçim: apexprobe (`cevaplar` + `fare`) ve apexpanel (`kaynak` + `fare`).
    fn sample_backup(kind: &str) -> String {
        let fare = serde_json::json!({
            "211": rec(0xD3, 0), "212_p0": rec(0xD4, 0), "212_p1": rec(0xD4, 1),
        });
        let doc = if kind == "apexpanel" {
            serde_json::json!({"tarih": "x", "kaynak": "apexpanel", "fare": fare})
        } else {
            serde_json::json!({"tarih": "x", "cevaplar": {}, "fare": fare})
        };
        doc.to_string()
    }

    fn matrix_reply(idx3: [u8; 4]) -> [u8; 64] {
        let mut r = [0u8; 64];
        for (i, c) in [
            [1u8, 0, 0xF0, 0],
            [1, 0, 0xF1, 0],
            [1, 0, 0xF2, 0],
            idx3,
            [1, 0, 0xF3, 0],
            [0x14, 0, 0, 0],
        ]
        .iter()
        .enumerate()
        {
            r[4 * i..4 * i + 4].copy_from_slice(c);
        }
        r
    }

    #[test]
    fn set_key_plan_guards_indices_and_left_click() {
        let m = matrix_reply([1, 0, 0xF4, 0]);
        // Yalnızca 1..=4; sol tık (0) ve DPI tuşu (5) ve ötesi reddedilir.
        for bad in [0u8, 5, 6, 15, 16] {
            assert!(plan_set_key(&m, 0, bad, [1, 0, 0xF3, 0]).is_err(), "{bad}");
        }
        let same = plan_set_key(&m, 0, 3, [1, 0, 0xF4, 0]).unwrap();
        assert!(!same.changed);
        let diff = plan_set_key(&m, 1, 3, [1, 0, 0xF3, 0]).unwrap();
        assert!(diff.changed);
        assert_eq!(
            (diff.packet.0[0], diff.packet.0[1], diff.packet.0[2]),
            (0x50, 1, 3)
        );
        assert_eq!(&diff.packet.0[8..12], &[1, 0, 0xF3, 0]);
        // Sol tık 0. girişte değilse hiçbir şey kurulmaz.
        let mut broken = m;
        broken[..4].copy_from_slice(&[0, 0, 0, 0]);
        assert!(plan_set_key(&broken, 0, 3, [1, 0, 0xF3, 0]).is_err());
    }

    #[test]
    fn set_key_verify_rejects_collateral_changes() {
        let before = matrix_reply([1, 0, 0xF4, 0]);
        let want = [1, 0, 0xF3, 0];
        assert!(verify_set_key(&before, &matrix_reply(want), 3, want));
        // Hedef değişmedi.
        assert!(!verify_set_key(&before, &before, 3, want));
        // Başka bir giriş de değişti.
        let mut wrong = matrix_reply(want);
        wrong[4..8].copy_from_slice(&[0, 0, 0, 0]);
        assert!(!verify_set_key(&before, &wrong, 3, want));
    }

    #[test]
    fn set_key_requires_keymatrix_in_backup() {
        let m = hex_flat(&matrix_reply([1, 0, 0xF4, 0]));
        let ok = |v: &str| check_backup_keymatrix(&serde_json::json!({"fare": {"208": v}}), 0);
        assert!(ok(&m).is_ok());
        assert!(ok(&format!("YANKISIZ: {m}")).is_ok());
        assert!(ok(&format!("HATA: {m}")).is_err());
        assert!(ok("00 00").is_err());
        assert!(ok(&hex_flat(&[0u8; 64])).is_err());
        assert!(check_backup_keymatrix(&serde_json::json!({"fare": {}}), 0).is_err());
        // Hedef yuvanın kaydı aranır: yalnızca `208` varsa yuva 1 yazımı yedeksiz sayılır.
        let only0 = serde_json::json!({"fare": {"208": m}});
        assert!(check_backup_keymatrix(&only0, 0).is_ok());
        assert!(check_backup_keymatrix(&only0, 1).is_err());
        let both = serde_json::json!({"fare": {"208": m, "208_p1": format!("YANKISIZ: {m}")}});
        assert!(check_backup_keymatrix(&both, 1).is_ok());
        // Sol tık 0. girişte değilse yedek yeterli sayılmaz.
        let mut other = matrix_reply([1, 0, 0xF4, 0]);
        other[..4].copy_from_slice(&[1, 0, 0xF1, 0]);
        assert!(ok(&hex_flat(&other)).is_err());
    }

    #[test]
    fn keys_commands_parse() {
        let c = Cli::try_parse_from(["apexprobe", "keys", "--yuva", "1"]).unwrap();
        let Command::Keys(a) = c.command else {
            panic!()
        };
        assert_eq!(a.slot, Some(1));
        let c = Cli::try_parse_from([
            "apexprobe",
            "set-key",
            "--yuva",
            "0",
            "--indeks",
            "3",
            "--kod",
            "01 00 F4 00",
        ])
        .unwrap();
        let Command::SetKey(a) = c.command else {
            panic!()
        };
        assert_eq!(
            (a.slot, a.index, a.code, a.flag.yaz),
            (0, 3, [1, 0, 0xF4, 0], false)
        );
        assert!(Cli::try_parse_from([
            "apexprobe",
            "set-key",
            "--yuva",
            "0",
            "--indeks",
            "3",
            "--kod",
            "01 00"
        ])
        .is_err());
        // Yalnızca yuva 0 ve 1 kabul edilir.
        for bad in ["2", "7", "8"] {
            assert!(
                Cli::try_parse_from([
                    "apexprobe",
                    "set-key",
                    "--yuva",
                    bad,
                    "--indeks",
                    "3",
                    "--kod",
                    "01 00 F4 00"
                ])
                .is_err(),
                "{bad}"
            );
        }
    }

    fn backup_err(doc: serde_json::Value) -> String {
        check_backup_doc(&doc).unwrap_err()
    }

    #[test]
    fn backup_content_empty_object_rejected() {
        assert!(backup_err(serde_json::json!({})).contains("fare"));
        assert!(backup_err(serde_json::json!([1])).contains("nesne"));
    }

    #[test]
    fn backup_content_missing_211_rejected() {
        let d = serde_json::json!({"fare": {"212_p0": rec(0xD4, 0), "212_p1": rec(0xD4, 1)}});
        assert!(backup_err(d).contains("211 kaydı eksik"));
    }

    #[test]
    fn backup_content_flagged_212_rejected() {
        let d = serde_json::json!({"fare": {
            "211": rec(0xD3, 0), "212_p0": rec(0xD4, 0),
            "212_p1": format!("GEÇERSİZ: {}", rec(0xD4, 1)),
        }});
        assert!(backup_err(d).contains("212_p1 kaydı geçersiz"));
    }

    #[test]
    fn backup_content_short_hex_and_wrong_echo_rejected() {
        let short = "D3 00 00";
        let d = serde_json::json!({"fare": {
            "211": short, "212_p0": rec(0xD4, 0), "212_p1": rec(0xD4, 1),
        }});
        assert!(backup_err(d).contains("211 kaydı geçersiz"));
        let d = serde_json::json!({"fare": {
            "211": rec(0xAD, 0), "212_p0": rec(0xD4, 0), "212_p1": rec(0xD4, 1),
        }});
        assert!(backup_err(d).contains("yanlış komut yankısı"));
        let d = serde_json::json!({"fare": {
            "211": rec(0xD3, 0), "212_p0": rec(0xD4, 1), "212_p1": rec(0xD4, 1),
        }});
        assert!(backup_err(d).contains("yanlış yuvadan"));
    }

    #[test]
    fn backup_content_real_formats_accepted() {
        for kind in ["apexprobe", "apexpanel"] {
            let doc: serde_json::Value = serde_json::from_str(&sample_backup(kind)).unwrap();
            assert!(check_backup_doc(&doc).is_ok(), "{kind}");
        }
    }

    #[test]
    fn profile_args_limited_to_0_7() {
        assert!(Cli::try_parse_from(["apexprobe", "set-profile", "8"]).is_err());
        assert!(Cli::try_parse_from(["apexprobe", "set-profile", "7"]).is_ok());
        assert!(
            Cli::try_parse_from(["apexprobe", "set-dpi", "--active", "0", "--profile", "8"])
                .is_err()
        );
        assert!(Cli::try_parse_from(["apexprobe", "write-same", "212", "--profile", "9"]).is_err());
    }

    #[test]
    fn write_same_builds_unchanged_packets() {
        let r = reply_211();
        let p = build_write_same(211, &r).unwrap().packet;
        assert_eq!(p, set_options0(&r, &Options0Change::default()).unwrap());
        assert_eq!(p.0[0], 83);
        let r = reply_212();
        let p = build_write_same(212, &r).unwrap().packet;
        assert_eq!(p.0[0], 84);
        assert_eq!(p.0[8..64], r[8..64]);
        assert!(build_write_same(133, &r).is_err());
    }

    #[test]
    fn set_rate_and_debounce_plans() {
        let r = reply_211();
        let plan = build_set_rate(&r, 1000).unwrap();
        assert!(plan.changed);
        assert_eq!((plan.packet.0[0], plan.packet.0[9]), (83, 1));
        // Mevcut hız (4000 Hz) tekrar istenirse gönderilmez.
        assert!(!build_set_rate(&r, 4000).unwrap().changed);
        assert!(build_set_rate(&r, 3000)
            .unwrap_err()
            .0
            .contains("desteklenmiyor"));
        let plan = build_set_debounce(&r, 8).unwrap();
        assert!(plan.changed);
        assert_eq!(plan.packet.0[10], 8);
        assert!(!build_set_debounce(&r, 4).unwrap().changed);
        assert!(build_set_debounce(&r, 51).is_err());
        // Bozuk dayanak cevap (aralık dışı hız kodu) yazmaya izin vermez.
        let mut bad = reply_211();
        bad[9] = 0x55;
        assert!(build_set_rate(&bad, 1000).is_err());
    }

    #[test]
    fn set_dpi_plan() {
        let r = reply_212();
        let (plan, stages, active) = build_set_dpi(&r, Some((1, 1000)), None).unwrap();
        assert!(plan.changed);
        assert_eq!(stages, vec![400, 1000, 1200, 1600, 2400, 3200, 0, 0]);
        assert_eq!(active, 1);
        assert_eq!(plan.packet.0[10..12], 1000u16.to_le_bytes());
        assert_eq!(plan.packet.0[26..28], 1000u16.to_le_bytes());
        let (plan, _, active) = build_set_dpi(&r, None, Some(3)).unwrap();
        assert!(plan.changed && active == 3 && plan.packet.0[2] == 3);
        // Aynı değer: gönderilmez.
        let (plan, _, _) = build_set_dpi(&r, Some((0, 400)), Some(1)).unwrap();
        assert!(!plan.changed);
        // Kapalı fiziksel yuva 6 etkinleştirilebilir; 8 kademe sınırının dışı reddedilir.
        let (plan, stages6, _) = build_set_dpi(&r, Some((6, 400)), None).unwrap();
        assert!(plan.changed && stages6[6] == 400);
        assert!(build_set_dpi(&r, Some((8, 400)), None)
            .unwrap_err()
            .0
            .contains("kademe 8 yok"));
        assert!(build_set_dpi(&r, Some((0, 42050)), None).is_err());
        assert!(build_set_dpi(&r, None, Some(6)).is_err());
        assert!(build_set_dpi(&r, None, None).is_err());
    }

    #[test]
    fn set_profile_plan() {
        let p = build_set_profile(1, 0).unwrap();
        assert!(p.changed);
        assert_eq!((p.packet.0[0], p.packet.0[1]), (5, 1));
        assert!(!build_set_profile(1, 1).unwrap().changed);
        assert!(build_set_profile(8, 0).is_err());
    }

    #[test]
    fn diff_report_text() {
        let a = reply_211();
        assert_eq!(diff_report(&a, &a), "aynı");
        let mut b = a;
        b[9] = 0x01;
        b[10] = 0x08;
        assert_eq!(diff_report(&a, &b), "fark: [9] 82 -> 01, [10] 04 -> 08");
        // [0..8] farkı (komut yankısı/sağlama) raporlanmaz.
        let mut c = a;
        c[7] = 0;
        assert_eq!(diff_report(&a, &c), "aynı");
    }

    // ---- wired-check ----

    use std::cell::RefCell;

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        /// İlk debounce DEĞİŞTİREN 83 yazımı +5 bozuk saklanır (geri yazım düzgün).
        DebounceOnce,
        /// Debounce değiştiren her 83 yazımı bozuk saklanır (geri yükleme de başarısız).
        DebounceAlways,
        /// İlk 84 yazımı bir baytı bozar.
        Set84Once,
        /// İlk 84 yazımı başlıktaki etkin kademe baytını (`[2]`) bozar.
        Set84HeaderOnce,
        /// (b) adımındaki SET (2. SET) orijinal sürücü hatası verir; paket gitmez.
        DriverOnSet2,
        /// (b) SET'inden sonraki her okuma orijinal sürücü hatası verir.
        DriverAfterSet2,
    }

    struct WState {
        o0: [u8; 64],
        o1: [[u8; 64]; 8],
        active: u8,
        sets: Vec<Packet>,
        fault: Fault,
        fired: bool,
    }

    struct FakeWired(RefCell<WState>);

    impl FakeWired {
        fn new(hz: u32, fault: Fault) -> FakeWired {
            let mut o0 = [0u8; 64];
            o0[0] = 0xD3;
            o0[9] = rate_code(hz).unwrap();
            o0[10] = 4;
            o0[24] = 0x01;
            o0[40..46].copy_from_slice(&[0x14, 0x00, 0x00, 0x00, 0x2C, 0x01]);
            o0[50] = 100;
            o0[51] = 100;
            o0[52] = 1;
            let mut r1 = [0u8; 64];
            r1[0] = 0xD4;
            r1[3] = 8;
            for (i, v) in [800u16, 1600, 3200].iter().enumerate() {
                r1[8 + 2 * i..10 + 2 * i].copy_from_slice(&v.to_le_bytes());
                r1[24 + 2 * i..26 + 2 * i].copy_from_slice(&v.to_le_bytes());
            }
            r1[40] = 0xFF;
            FakeWired(RefCell::new(WState {
                o0,
                o1: [r1; 8],
                active: 0,
                sets: Vec::new(),
                fault,
                fired: false,
            }))
        }

        fn sets(&self) -> Vec<u8> {
            self.0.borrow().sets.iter().map(Packet::cmd).collect()
        }
    }

    impl WiredIo for FakeWired {
        fn get(&self, p: &Packet) -> Result<[u8; 64], HidError> {
            let s = self.0.borrow();
            if s.fault == Fault::DriverAfterSet2 && s.sets.len() >= 2 {
                return Err(HidError::OriginalDriverRunning);
            }
            match p.cmd() {
                211 => {
                    let mut r = s.o0;
                    r[8] = s.active;
                    Ok(r)
                }
                212 => {
                    let mut r = s.o1[usize::from(p.0[1])];
                    r[1] = p.0[1];
                    Ok(r)
                }
                208 => {
                    let mut r = [0u8; 64];
                    for (i, c) in [0xF0u8, 0xF1, 0xF2, 0xF4, 0xF3].iter().enumerate() {
                        r[4 * i..4 * i + 4].copy_from_slice(&[1, 0, *c, 0]);
                    }
                    Ok(r)
                }
                c => panic!("beklenmeyen GET {c}"),
            }
        }

        fn set(&self, p: &Packet) -> Result<(), HidError> {
            check(p.cmd(), SafetyMode::Write)?;
            let mut s = self.0.borrow_mut();
            if s.fault == Fault::DriverOnSet2 && s.sets.len() == 1 {
                return Err(HidError::OriginalDriverRunning);
            }
            s.sets.push(*p);
            match p.cmd() {
                83 => {
                    let changes_debounce = p.0[10] != s.o0[10];
                    let corrupt = changes_debounce
                        && match s.fault {
                            Fault::DebounceAlways => true,
                            Fault::DebounceOnce => !s.fired,
                            _ => false,
                        };
                    for (x, y) in [(8, 11), (12, 17), (24, 48), (50, 61)] {
                        s.o0[x..y].copy_from_slice(&p.0[x..y]);
                    }
                    if corrupt {
                        s.fired = true;
                        s.o0[10] = p.0[10].wrapping_add(5);
                    }
                }
                84 => {
                    let a = usize::from(s.active);
                    let mut r = p.0;
                    r[0] = 0xD4;
                    if s.fault == Fault::Set84Once && !s.fired {
                        s.fired = true;
                        r[8] ^= 0x01;
                    }
                    if s.fault == Fault::Set84HeaderOnce && !s.fired {
                        s.fired = true;
                        r[2] ^= 0x01;
                    }
                    s.o1[a] = r;
                }
                c => panic!("beklenmeyen SET {c}"),
            }
            Ok(())
        }
    }

    fn run_check(f: &FakeWired, yaz: bool) -> (Result<(), ProbeError>, String) {
        let mut out = Vec::new();
        let r = wired_check(f, yaz, Duration::ZERO, &mut |s| out.push(s));
        (r, out.join("\n"))
    }

    #[test]
    fn wired_check_without_yaz_reads_and_sends_nothing() {
        let f = FakeWired::new(1000, Fault::None);
        let (r, out) = run_check(&f, false);
        assert!(r.is_ok(), "{r:?}");
        assert!(f.0.borrow().sets.is_empty(), "paket gönderilmedi");
        assert!(out.contains("211 (OPTIONPARAM0)"), "{out}");
        assert!(
            out.contains("212 yuva 0") && out.contains("212 yuva 1"),
            "{out}"
        );
        assert!(
            out.contains("208 yuva 1") && out.contains("01 00 F0 00"),
            "{out}"
        );
        assert!(out.contains("--yaz yok"), "{out}");
    }

    #[test]
    fn wired_check_yaz_writes_three_steps_and_restores_everything() {
        // 4000 Hz: hız bayt'ı hiçbir pakette değişmez.
        let f = FakeWired::new(4000, Fault::None);
        let (o0, o1) = {
            let s = f.0.borrow();
            (s.o0, s.o1)
        };
        let (r, out) = run_check(&f, true);
        assert!(r.is_ok(), "{r:?}\n{out}");
        // (a) 83, (b) 83 + geri yazım 83, (c) 84.
        assert_eq!(f.sets(), vec![83, 83, 83, 84]);
        let s = f.0.borrow();
        assert!(
            s.sets
                .iter()
                .filter(|p| p.cmd() == 83)
                .all(|p| p.0[9] == o0[9]),
            "hız yazılmadı"
        );
        assert_eq!(s.sets[1].0[10], 5, "debounce 4 -> 5");
        assert_eq!(s.sets[2].0[10], 4, "özgün debounce geri yazıldı");
        assert_eq!(s.o0[8..64], o0[8..64]);
        assert_eq!(s.o1[0][8..64], o1[0][8..64]);
        assert!(out.contains("not: tarama hızı 4000 Hz"), "{out}");
        assert!(out.contains("wired-write = true"), "{out}");
    }

    #[test]
    fn wired_check_debounce_mismatch_restores_original_and_fails() {
        let f = FakeWired::new(1000, Fault::DebounceOnce);
        let orig = f.0.borrow().o0;
        let (r, out) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(e.contains("DOĞRULANAMADI"), "{e}");
        assert_eq!(
            f.sets(),
            vec![83, 83, 83],
            "(c)'ye geçilmedi, özgün geri yazıldı"
        );
        assert_eq!(
            f.0.borrow().o0[8..64],
            orig[8..64],
            "özgün değer geri geldi"
        );
        assert!(out.contains("geri yüklendi (doğrulandı)"), "{out}");
    }

    #[test]
    fn wired_check_reports_when_restore_also_fails() {
        let f = FakeWired::new(1000, Fault::DebounceAlways);
        let (r, out) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(e.contains("geri DOĞRULANAMADI"), "{e}");
        assert!(out.contains("UYARI"), "{out}");
        assert_eq!(f.sets(), vec![83, 83, 83]);
    }

    #[test]
    fn wired_check_set84_mismatch_restores_original_and_fails() {
        let f = FakeWired::new(1000, Fault::Set84Once);
        let o1 = f.0.borrow().o1[0];
        let (r, _) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(
            e.contains("(c) DOĞRULANAMADI") && e.contains("geri yazıldı"),
            "{e}"
        );
        assert_eq!(f.sets(), vec![83, 83, 83, 84, 84]);
        assert_eq!(f.0.borrow().o1[0][8..64], o1[8..64]);
    }

    #[test]
    fn wired_check_set84_header_mismatch_is_detected_and_restored() {
        let f = FakeWired::new(1000, Fault::Set84HeaderOnce);
        let o1 = f.0.borrow().o1[0];
        let (r, _) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(e.contains("(c) DOĞRULANAMADI"), "{e}");
        assert_eq!(f.sets(), vec![83, 83, 83, 84, 84]);
        assert_eq!(f.0.borrow().o1[0][1..7], o1[1..7], "başlık geri geldi");
    }

    #[test]
    fn wired_check_driver_error_on_step_b_set_sends_and_restores_nothing() {
        let f = FakeWired::new(1000, Fault::DriverOnSet2);
        let (r, out) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(e.contains("paket gönderilmedi"), "{e}");
        assert_eq!(f.sets(), vec![83], "yalnızca (a); geri yazma yok");
        assert!(!out.contains("UYARI"), "{out}");
        assert!(!out.contains("geri yazılıyor"), "{out}");
    }

    #[test]
    fn wired_check_driver_error_after_step_b_set_does_not_touch_device_again() {
        let f = FakeWired::new(1000, Fault::DriverAfterSet2);
        let (r, out) = run_check(&f, true);
        let e = r.unwrap_err().0;
        assert!(e.contains("geri yazılamadı"), "{e}");
        assert_eq!(f.sets(), vec![83, 83], "geri yazma (3. SET) yapılmadı");
        assert!(!out.contains("geri yazılıyor"), "{out}");
    }

    #[test]
    fn debounce_target_differs_and_stays_small() {
        for orig in 0..=50u8 {
            let t = debounce_target(orig);
            assert_ne!(t, orig, "{orig}");
            assert!(t <= WIRED_DEBOUNCE_MAX, "{orig} -> {t}");
        }
        assert_eq!(debounce_target(4), 5);
        assert_eq!(debounce_target(9), 10);
        assert_eq!(debounce_target(10), 9);
    }

    #[test]
    fn wired_check_parses_and_yaz_is_opt_in() {
        let c = Cli::try_parse_from(["apexprobe", "wired-check"]).unwrap();
        let Command::WiredCheck(a) = c.command else {
            panic!()
        };
        assert!(!a.flag.yaz);
        let c = Cli::try_parse_from(["apexprobe", "wired-check", "--yaz"]).unwrap();
        let Command::WiredCheck(a) = c.command else {
            panic!()
        };
        assert!(a.flag.yaz);
    }

    #[test]
    fn echo_checked_flags_stale_reply_and_keeps_raw() {
        let req = build_mouse_request(MOUSE_GET_KEYMATRIX, &[]).unwrap();
        let mut r = [0u8; 64];
        r[0] = 0x01;
        r[2] = 0xF0;
        match echo_checked(&req, r) {
            Err(HidError::InvalidResponse { expected, got, raw }) => {
                assert_eq!((expected, got, *raw), (MOUSE_GET_KEYMATRIX, 0x01, r));
            }
            other => panic!("{other:?}"),
        }
        r[0] = MOUSE_GET_KEYMATRIX;
        assert!(echo_checked(&req, r).is_ok());
    }

    #[test]
    fn wired_backup_has_same_fare_format_and_passes_checks() {
        // Kablolu okumalar: 211, 212_p0/p1 yankılı; 208/208_p1 yankısız ("YANKISIZ:").
        let mut probes = Vec::new();
        for (key, name, value, bytes) in mouse_items() {
            let req = build_mouse_request(value, &bytes).unwrap();
            let mut raw = [0u8; 64];
            let result = match value {
                MOUSE_GET_KEYMATRIX => {
                    for (i, c) in [0xF0u8, 0xF1, 0xF2, 0xF4, 0xF3].iter().enumerate() {
                        raw[4 * i..4 * i + 4].copy_from_slice(&[1, 0, *c, 0]);
                    }
                    echo_checked(&req, raw).map_err(mouse_fail)
                }
                MOUSE_GET_OPTIONPARAM1 => {
                    raw[0] = 0xD4;
                    raw[1] = bytes[0].1;
                    echo_checked(&req, raw).map_err(mouse_fail)
                }
                _ => {
                    raw[0] = value;
                    if value == MOUSE_GET_OPTIONPARAM0 {
                        raw[0] = 0xD3;
                    }
                    echo_checked(&req, raw).map_err(mouse_fail)
                }
            };
            probes.push(Probe {
                key,
                name,
                value,
                request: Some(req),
                result,
            });
        }
        let c = Common {
            device: DeviceArg::Wired,
            pos: PosArg::Bit7,
            algo: AlgoArg::Inv,
            delay_ms: 10,
        };
        let doc = backup_doc(
            "t",
            &c,
            "AJ159",
            (serde_json::Map::new(), 0),
            backup_answers(&probes),
            None,
        );
        assert!(doc.get("durum_f7").is_none(), "röle durumu kabloluda yok");
        let fare = doc["fare"].as_object().unwrap();
        for k in ["211", "212_p0", "212_p1", "208", "208_p1"] {
            assert!(fare.contains_key(k), "{k}");
        }
        assert!(fare["208"]
            .as_str()
            .unwrap()
            .starts_with("YANKISIZ: 01 00 F0 00"));
        assert!(check_backup_keymatrix(&doc, 0).is_ok());
        assert!(check_backup_keymatrix(&doc, 1).is_ok());
    }

    // ---- screen-test / clock ----

    fn pattern_pixel(rgb: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * usize::from(SCREEN_W) + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    }

    #[test]
    fn test_pattern_corners() {
        let rgb = build_test_pattern();
        assert_eq!(rgb.len(), 128 * 128 * 3);
        // Sol üst: kırmızı 16×16 blok.
        assert_eq!(pattern_pixel(&rgb, 0, 0), [255, 0, 0]);
        assert_eq!(pattern_pixel(&rgb, 15, 0), [255, 0, 0]);
        assert_eq!(pattern_pixel(&rgb, 0, 15), [255, 0, 0]);
        assert_eq!(pattern_pixel(&rgb, 15, 15), [255, 0, 0]);
        // Sağ üst: yeşil 16×16 blok.
        assert_eq!(pattern_pixel(&rgb, 112, 0), [0, 255, 0]);
        assert_eq!(pattern_pixel(&rgb, 127, 0), [0, 255, 0]);
        assert_eq!(pattern_pixel(&rgb, 112, 15), [0, 255, 0]);
        assert_eq!(pattern_pixel(&rgb, 127, 15), [0, 255, 0]);
        // Sol alt: mavi 16×16 blok.
        assert_eq!(pattern_pixel(&rgb, 0, 112), [0, 0, 255]);
        assert_eq!(pattern_pixel(&rgb, 15, 112), [0, 0, 255]);
        assert_eq!(pattern_pixel(&rgb, 0, 127), [0, 0, 255]);
        assert_eq!(pattern_pixel(&rgb, 15, 127), [0, 0, 255]);
        // Sağ alt: beyaz 16×16 blok.
        assert_eq!(pattern_pixel(&rgb, 112, 112), [255, 255, 255]);
        assert_eq!(pattern_pixel(&rgb, 127, 112), [255, 255, 255]);
        assert_eq!(pattern_pixel(&rgb, 112, 127), [255, 255, 255]);
        assert_eq!(pattern_pixel(&rgb, 127, 127), [255, 255, 255]);
    }

    #[test]
    fn test_pattern_background_and_yellow_bar() {
        let rgb = build_test_pattern();
        // Koyu mavi arka plan (ör. merkez ve blokların hemen yanı).
        assert_eq!(pattern_pixel(&rgb, 64, 64), [0, 0, 128]);
        assert_eq!(pattern_pixel(&rgb, 16, 0), [0, 0, 128]);
        assert_eq!(pattern_pixel(&rgb, 64, 111), [0, 0, 128]);
        // 4 px sarı çubuk: üst blokların altında, tam genişlikte (`y` 16..20).
        for y in 16..20 {
            assert_eq!(pattern_pixel(&rgb, 0, y), [255, 255, 0], "y={y}");
            assert_eq!(pattern_pixel(&rgb, 64, y), [255, 255, 0], "y={y}");
            assert_eq!(pattern_pixel(&rgb, 127, y), [255, 255, 0], "y={y}");
        }
        assert_eq!(pattern_pixel(&rgb, 64, 20), [0, 0, 128]);
    }

    #[test]
    fn screen_erase_parses() {
        let c = Cli::try_parse_from(["apexprobe", "screen-erase"]).unwrap();
        let Command::ScreenErase(a) = c.command else {
            panic!()
        };
        assert!(!a.flag.yaz);
    }

    #[test]
    fn screen_test_and_clock_parse() {
        let c = Cli::try_parse_from(["apexprobe", "screen-test"]).unwrap();
        let Command::ScreenTest(a) = c.command else {
            panic!()
        };
        assert_eq!((a.katman, a.flag.yaz), (5, false));
        let c =
            Cli::try_parse_from(["apexprobe", "screen-test", "--katman", "1", "--yaz"]).unwrap();
        let Command::ScreenTest(a) = c.command else {
            panic!()
        };
        assert_eq!((a.katman, a.flag.yaz), (1, true));
        assert_eq!(a.bekle, 3);
        let c = Cli::try_parse_from(["apexprobe", "screen-test", "--bekle", "20"]).unwrap();
        let Command::ScreenTest(a) = c.command else {
            panic!()
        };
        assert_eq!(a.bekle, 20);
        assert!(Cli::try_parse_from(["apexprobe", "screen-test", "--bekle", "0"]).is_err());
        for bad in ["0", "6"] {
            assert!(
                Cli::try_parse_from(["apexprobe", "screen-test", "--katman", bad]).is_err(),
                "{bad}"
            );
        }
        let c = Cli::try_parse_from(["apexprobe", "clock"]).unwrap();
        let Command::Clock(a) = c.command else {
            panic!()
        };
        assert!(!a.flag.yaz);
        let c = Cli::try_parse_from(["apexprobe", "clock", "--yaz"]).unwrap();
        let Command::Clock(a) = c.command else {
            panic!()
        };
        assert!(a.flag.yaz);
    }

    #[test]
    fn tune_bisects_between_bad_and_good() {
        assert_eq!(next_gap(1, 10), Some(5));
        assert_eq!(next_gap(1, 5), Some(3));
        assert_eq!(next_gap(5, 10), Some(7));
        assert_eq!(next_gap(4, 5), None);
        // Her cevap dizisi en çok 4 denemede biter.
        for limit in 2..=10u64 {
            let (mut lo, mut hi, mut n) = (1, 10, 0);
            while let Some(m) = next_gap(lo, hi) {
                n += 1;
                if m >= limit {
                    hi = m;
                } else {
                    lo = m;
                }
            }
            assert_eq!(hi, limit);
            assert!(n <= 4, "{limit}: {n}");
        }
        assert_ne!(build_tune_pattern(1), build_tune_pattern(2));
    }

    #[test]
    fn screen_test_packets_use_katman_index() {
        let (prepare, packets) = build_screen_test(5).unwrap();
        assert_eq!(
            (prepare.0[0], prepare.0[1], prepare.0[2], prepare.0[3]),
            (165, 4, 1, 0)
        );
        assert_eq!(packets.len(), 586);
        assert_eq!(
            (packets[0].0[0], packets[0].0[1], packets[0].0[2]),
            (37, 4, 1)
        );
        let (prepare, _) = build_screen_test(1).unwrap();
        assert_eq!(prepare.0[1], 0);
        assert!(build_screen_test(0).is_err());
        assert!(build_screen_test(6).is_err());
    }
}
