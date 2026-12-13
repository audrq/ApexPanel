//! apexprobe komutları: yalnızca okuma (GET) komutları gönderir.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use apex_hid::{
    list, list_vendor_inputs, DeviceInfo, DeviceKind, HidError, Transport, VendorInput,
};
use apex_proto::cmd::{
    DONGLE_GET_STATUS, GET_BATTERY_CANDIDATES, MOUSE_GET_OPTIONPARAM0, MOUSE_GET_OPTIONPARAM1,
    MOUSE_NO_ECHO, MOUSE_READ_COMMANDS, READ_COMMANDS, RELAY_STATUS,
};
use apex_proto::{
    apply_checksum, check, decode_dongle_status, decode_dpi, decode_input_report, decode_options0,
    decode_relay_status, is_invalid_response, ChecksumAlgo, ChecksumPos, InputEvent, Packet,
    SafetyMode,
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
}

#[derive(Debug, Parser)]
#[command(name = "apexprobe", about = "ApexPanel salt-okuma keşif aracı")]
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

/// Röleyle okunacak fare komutları; OPTIONPARAM1 için profil 0 ve 1 ayrı (`212_p0`, `212_p1`).
fn mouse_items() -> Vec<MouseItem> {
    let mut items = Vec::new();
    for (name, v) in MOUSE_READ_COMMANDS {
        if *v == MOUSE_GET_OPTIONPARAM1 {
            for p in [0u8, 1] {
                items.push((format!("{v}_p{p}"), name.to_string(), *v, vec![(1, p)]));
            }
        } else {
            items.push((v.to_string(), name.to_string(), *v, Vec::new()));
        }
    }
    items
}

/// Fare okumalarını röleyle yapar; yalnızca aygıt G/Ç zaman aşımında (`Timeout`) aktarımı yeniden açar
/// (açılamazsa hata yayılır, örn. orijinal sürücü çalışıyorsa).
fn probe_mouse(info: &DeviceInfo, gap: Duration) -> Result<Vec<Probe>, ProbeError> {
    let mut t = Transport::open(info)?;
    let mut out = Vec::new();
    for (i, (key, name, value, bytes)) in mouse_items().into_iter().enumerate() {
        if i > 0 {
            sleep(gap);
        }
        let (request, result) = match build_mouse_request(value, &bytes) {
            Err(e) => (None, Err(ProbeFail::Other(e.0))),
            Ok(p) => {
                let r = t.exchange_mouse(&p, SafetyMode::ReadOnly);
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

fn cmd_backup(c: &Common) -> Result<(), ProbeError> {
    let (info, probes) = probe_all(c, Duration::from_millis(50))?;
    let (cevaplar, gecerli) = backup_answers(&probes);
    // Röle (fare okuması, F7) yalnızca alıcıda vardır; kablolu fareye gönderilmez.
    let relay = if c.device == DeviceArg::Dongle {
        let mouse = probe_mouse(&info, Duration::from_millis(50))?;
        let (fare, fare_gecerli) = backup_answers(&mouse);
        Some((fare, fare_gecerli, relay_status_hex(&info)))
    } else {
        None
    };
    let now = chrono::Local::now();
    let mut doc = serde_json::json!({
        "tarih": now.to_rfc3339(),
        "aygıt": format!("{} ({})", c.device.name(), info.product),
        "pos": c.pos.name(),
        "algo": c.algo.name(),
        "gecerli_sayisi": gecerli,
        "cevaplar": cevaplar,
    });
    if let (Some((fare, fare_gecerli, durum_f7)), Some(obj)) = (relay, doc.as_object_mut()) {
        obj.insert("fare_gecerli_sayisi".into(), fare_gecerli.into());
        obj.insert("fare".into(), fare.into());
        obj.insert("durum_f7".into(), durum_f7.into());
    }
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
        assert_eq!(items.len(), MOUSE_READ_COMMANDS.len() + 1);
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
}
