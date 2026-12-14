//! Ayar penceresi (`apexpanel.exe --ui`): arka plan parçasından ayrı, Slint tabanlı süreç.
//! Arka plan parçası bu modüle hiç dokunmaz; pencere kapanınca süreç biter.

mod about_page;
mod battery_page;
mod bridge;
mod client;
mod filedlg;
mod keys;
mod keys_page;
mod model;
mod mouse_page;
mod profiles_page;
mod screen_page;

use crate::ipc::{PipeRequest, PipeResponse, StatusData, PIPE_NAME};
use bridge::Bridge;
use client::ClientError;
use model::EditState;
use slint::winit_030::winit::dpi::PhysicalSize;
use slint::winit_030::winit::platform::windows::{IconExtWindows, WindowExtWindows};
use slint::winit_030::winit::window::Icon;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Weak};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::null;
use std::rc::Rc;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

slint::include_modules!();

/// Pencere başlığı; ikinci örnek var olan pencereyi bu başlıkla bulur.
/// Arka plan parçasının gizli pencere başlığı "ApexPanelHub" olduğundan çakışmaz.
pub(crate) const PENCERE_BASLIGI: &str = "ApexPanel";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

type Done = Box<dyn FnOnce(&Rc<Shell>, Result<PipeResponse, ClientError>)>;

thread_local! {
    /// Köprü iş parçacığından gelen sonuçlar olay döngüsünde bu kayıt üzerinden `Shell`e ulaşır.
    static SHELL: RefCell<Option<Rc<Shell>>> = const { RefCell::new(None) };
}

/// Pencerenin ortak durumu: köprü, düzenleme durumu, bekleyen istek devamları. Sayfalar
/// (`mouse_page` gibi) `Rc<Shell>` tutar; yalnızca arayüz iş parçacığında kullanılır.
pub struct Shell {
    pub win: Weak<AppWindow>,
    bridge: Bridge,
    /// Yerel config kopyası; sayfalar buradan okur ve `edit` ile değiştirir, ardından
    /// `refresh_all` çağırır.
    pub state: RefCell<EditState>,
    loaded: Cell<bool>,
    loading: Cell<bool>,
    saving: Cell<bool>,
    /// Her başarılı kayıtta artar: uçuştaki bir `get_config` cevabı, kayıttan önce istendiyse
    /// eskimiştir ve atılır.
    save_gen: Cell<u64>,
    /// Arka plan parçasının çalışıp çalışmadığı (son durum cevabına göre).
    background_running: Cell<bool>,
    pending: RefCell<HashMap<u64, Done>>,
    next_id: Cell<u64>,
    /// "Ekran" sayfasının geçici durumu.
    screen: screen_page::View,
}

impl Shell {
    /// Köprüden istek gönderir; `done` cevap geldiğinde arayüz iş parçacığında çalışır.
    pub fn request(
        self: &Rc<Self>,
        req: PipeRequest,
        done: impl FnOnce(&Rc<Shell>, Result<PipeResponse, ClientError>) + 'static,
    ) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.pending.borrow_mut().insert(id, Box::new(done));
        self.bridge.send(req, move |res| {
            let _ = slint::invoke_from_event_loop(move || {
                let Some(sh) = SHELL.with(|s| s.borrow().clone()) else {
                    return;
                };
                let cb = sh.pending.borrow_mut().remove(&id);
                if let Some(cb) = cb {
                    cb(&sh, res);
                }
            });
        });
    }

    /// Başarılı cevabın `data` alanı; hata cevabı ve bağlantı hatası Türkçe metne çevrilir.
    pub fn ok_data(res: Result<PipeResponse, ClientError>) -> Result<serde_json::Value, String> {
        match res {
            Err(e) => Err(e.to_string()),
            Ok(r) if !r.ok => Err(r.error.unwrap_or_else(|| "bilinmeyen hata".into())),
            Ok(r) => Ok(r.data.unwrap_or_default()),
        }
    }

    /// Bilgi çubuğunu gösterir (`error` kırmızımsı); boş metin gizler.
    pub fn info(&self, text: impl Into<String>, error: bool) {
        if let Some(w) = self.win.upgrade() {
            w.set_info_text(text.into().into());
            w.set_info_error(error);
        }
    }

    /// Düzenlenen profili değiştirir (Fare, Tuşlar ve Profiller sayfalarının ortak seçicisi). Açık
    /// profil kutusu (sil/kopyala/yeniden adlandır) kapanır, tuş sayfasının geçici durumu sıfırlanır.
    pub fn select_profile(&self, index: i32) {
        {
            let mut st = self.state.borrow_mut();
            if let Some(name) = st
                .cfg
                .profiles
                .get(index.max(0) as usize)
                .map(|p| p.name.clone())
            {
                st.selected = name;
            }
        }
        self.reset_transient();
        self.refresh_all();
    }

    /// Düzenlenen profil ya da config yerine geçtiğinde geçersiz kalan arayüz durumları.
    fn reset_transient(&self) {
        if let Some(win) = self.win.upgrade() {
            profiles_page::close_dialog(&win);
            keys_page::reset_transient(&win);
            screen_page::reset_transient(self, &win);
        }
    }

    /// Düzenleme durumunu tüm sayfalara ve alt çubuğa yansıtır. Sonraki sayfalar kendi
    /// `refresh` çağrılarını buraya ekler.
    pub fn refresh_all(&self) {
        let Some(win) = self.win.upgrade() else {
            return;
        };
        let st = self.state.borrow();
        win.set_dirty(st.dirty);
        let names = st.profile_names();
        mouse_page::refresh(&win, &names, &st.selected, st.profile());
        keys_page::refresh(&win, &names, &st.selected, st.profile());
        profiles_page::refresh(&win, &st);
        // Profil yokken (fare henüz bağlanmadı) config boştur; kaydetmek yeni profilleri silerdi.
        let ready = self.loaded.get() && !st.cfg.profiles.is_empty();
        screen_page::refresh(self, &win, &st, ready);
        battery_page::refresh(&win, &st, ready);
        about_page::refresh(&win, &st, self.background_running.get());
    }

    fn handle_status(self: &Rc<Self>, r: Result<StatusData, ClientError>) {
        let running = r.is_ok();
        let (text, connected, err) = model::status_line(&r);
        if let Some(w) = self.win.upgrade() {
            w.set_status_text(text.into());
            w.set_connected(connected);
            w.set_error_text(err.unwrap_or_default().into());
            about_page::refresh(&w, &self.state.borrow(), running);
        }
        self.background_running.set(running);
        if let Ok(status) = &r {
            screen_page::on_status(self, status);
        }
        if running {
            self.load_config();
        }
    }

    /// Config'i arka plandan çeker: açılışta (ya da arka plan geç gelirse) ilk kez, sonra her durum
    /// yoklamasında; böylece tepsiden sabitleme, açılışta başlatma, yeni oluşan profiller ve yedek
    /// yolu gibi arka plan değişiklikleri yansır. Kullanıcı düzenlemişse (`dirty`) ya da kayıt
    /// sürüyorsa atlanır; kayıttan önce istenmiş eski cevap atılır.
    fn load_config(self: &Rc<Self>) {
        if self.loading.get() || self.saving.get() {
            return;
        }
        if self.loaded.get() && self.state.borrow().dirty {
            return;
        }
        self.loading.set(true);
        let gen = self.save_gen.get();
        self.request(PipeRequest::GetConfig, move |sh, res| {
            sh.loading.set(false);
            let missing = matches!(res, Err(ClientError::NoServer));
            match Shell::ok_data(res).and_then(|d| {
                serde_json::from_value::<crate::config::Config>(d)
                    .map_err(|e| format!("Ayarlar çözülemedi: {e}"))
            }) {
                Ok(cfg) => {
                    if sh.saving.get() || sh.save_gen.get() != gen {
                        return;
                    }
                    if !sh.loaded.get() {
                        *sh.state.borrow_mut() = EditState::new(cfg);
                        sh.loaded.set(true);
                        sh.refresh_all();
                    } else {
                        let changed = sh.state.borrow_mut().sync_saved(cfg);
                        if changed {
                            sh.reset_transient();
                            sh.refresh_all();
                        }
                    }
                }
                Err(_) if missing => {}
                Err(e) => sh.info(format!("Ayarlar yüklenemedi: {e}"), true),
            }
        });
    }

    fn save(self: &Rc<Self>) {
        if self.saving.get() || !self.state.borrow().dirty {
            return;
        }
        if self.state.borrow().cfg.profiles.is_empty() {
            self.info(
                "Henüz profil yok (fare bağlanınca oluşur); kaydedilirse profiller silinirdi.",
                true,
            );
            return;
        }
        if keys_page::has_pending() {
            self.info(
                "Klavye türü seçilen bir tuşa henüz tuş atanmadı: tuşu seçin ya da türü değiştirin.",
                true,
            );
            return;
        }
        let sent = self.state.borrow().cfg.clone();
        let original = sent.clone();
        self.store(
            sent,
            move |st, returned| st.apply_saved(&original, returned),
            |_, _| {},
        );
    }

    /// Yalnızca ekran bölümünü kaydeder (öteki sayfaların bekleyen düzenlemeleri uygulanmaz);
    /// sonucu `then`e bildirir.
    fn save_screen_then(self: &Rc<Self>, then: impl FnOnce(&Rc<Shell>, bool) + 'static) {
        let refuse = if self.saving.get() {
            Some("Kayıt sürüyor; bitince yeniden deneyin.")
        } else if self.state.borrow().saved.profiles.is_empty() {
            Some("Henüz profil yok (fare bağlanınca oluşur); tasarım kaydedilemez.")
        } else {
            None
        };
        if let Some(text) = refuse {
            self.info(text, true);
            then(self, false);
            return;
        }
        let sent = self.state.borrow().screen_save_config();
        let screen = sent.screen.clone();
        self.store(
            sent,
            move |st, returned| st.apply_screen_saved(&screen, returned),
            then,
        );
    }

    /// `set_config` gönderir; `apply` dönen config'i yerel duruma işler.
    fn store(
        self: &Rc<Self>,
        sent: crate::config::Config,
        apply: impl FnOnce(&mut EditState, crate::config::Config) + 'static,
        then: impl FnOnce(&Rc<Shell>, bool) + 'static,
    ) {
        self.saving.set(true);
        if let Some(w) = self.win.upgrade() {
            w.set_saving(true);
        }
        self.request(
            PipeRequest::SetConfig {
                config: Box::new(sent),
            },
            move |sh, res| {
                sh.saving.set(false);
                sh.save_gen.set(sh.save_gen.get() + 1);
                if let Some(w) = sh.win.upgrade() {
                    w.set_saving(false);
                }
                let mut ok = false;
                match Shell::ok_data(res) {
                    Err(e) => sh.info(format!("Kaydedilemedi: {e}"), true),
                    Ok(d) => {
                        let warnings: Vec<String> = d
                            .get("warnings")
                            .and_then(|w| serde_json::from_value(w.clone()).ok())
                            .unwrap_or_default();
                        match d
                            .get("config")
                            .and_then(|c| serde_json::from_value(c.clone()).ok())
                        {
                            Some(returned) => {
                                apply(&mut sh.state.borrow_mut(), returned);
                                sh.refresh_all();
                                if warnings.is_empty() {
                                    sh.info("Kaydedildi ve uygulandı.", false);
                                } else {
                                    sh.info(format!("Kaydedildi. {}", warnings.join(" · ")), false);
                                }
                                ok = true;
                            }
                            None => sh.info("Kaydedildi ama cevap çözülemedi.", true),
                        }
                    }
                }
                then(sh, ok);
            },
        );
    }

    fn install(self: &Rc<Self>, win: &AppWindow) {
        let sh = self.clone();
        win.on_save_clicked(move || sh.save());
        let sh = self.clone();
        win.on_revert_clicked(move || {
            sh.state.borrow_mut().revert();
            sh.reset_transient();
            sh.info("", false);
            sh.refresh_all();
        });
        let sh = self.clone();
        win.on_info_dismissed(move || sh.info("", false));
    }
}

/// Ayar penceresini çalıştırır; çıkış kodunu döndürür.
pub fn run() -> i32 {
    let name = wide("Local\\ApexPanel-Ayar");
    // SAFETY: ad sıfır sonlandırmalı; tutamaç süreç sonuna dek bilerek açık tutulur.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    // SAFETY: CreateMutexW'den hemen sonra çağrılır.
    if handle.is_null() {
        return 1;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        one_getir();
        return 0;
    }

    let pencere = match AppWindow::new() {
        Ok(p) => p,
        Err(_) => return 1,
    };

    simge_yazi_tipi(&pencere);
    pencere_simgesi(&pencere);

    let shell = Rc::new(Shell {
        win: pencere.as_weak(),
        bridge: Bridge::start(PIPE_NAME.to_string(), |r| {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
                    sh.handle_status(r);
                }
            });
        }),
        state: RefCell::new(EditState::default()),
        loaded: Cell::new(false),
        loading: Cell::new(false),
        saving: Cell::new(false),
        save_gen: Cell::new(0),
        background_running: Cell::new(false),
        pending: RefCell::new(HashMap::new()),
        next_id: Cell::new(0),
        screen: Default::default(),
    });
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    shell.install(&pencere);
    mouse_page::install(&shell, &pencere);
    keys_page::install(&shell, &pencere);
    profiles_page::install(&shell, &pencere);
    screen_page::install(&shell, &pencere);
    battery_page::install(&shell, &pencere);
    about_page::install(&shell, &pencere);
    shell.refresh_all();

    // İlk durum ve config yoklamayı beklemeden istenir (yoklama 1 sn sonra başlar).
    shell.request(PipeRequest::Status, |sh, res| {
        sh.handle_status(bridge::status_from(res));
    });
    shell.load_config();

    let ok = pencere.run().is_ok();
    // Pencere kapanınca süreç hemen biter: köprüyü beklemek (süren bir boru isteği 120 sn'ye kadar
    // sürebilir) süreci ve tek örnek kilidini görünmez biçimde açık tutardı. Çıkışta işletim sistemi
    // iş parçacığını, boruyu ve mutex'i serbest bırakır.
    std::process::exit(i32::from(!ok));
}

/// Windows 10'da "Segoe Fluent Icons" yoktur; aynı kod noktaları MDL2 Assets'te de vardır.
fn simge_yazi_tipi(pencere: &AppWindow) {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    if !std::path::Path::new(&windows)
        .join("Fonts\\SegoeIcons.ttf")
        .exists()
    {
        pencere
            .global::<Theme>()
            .set_icon_font("Segoe MDL2 Assets".into());
    }
}

/// Başlık çubuğu ve görev çubuğu simgesini exe kaynağından verir. winit penceresi olay döngüsü
/// başlayınca oluştuğundan beklenir.
fn pencere_simgesi(pencere: &AppWindow) {
    let zayif = pencere.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(pencere) = zayif.upgrade() else {
            return;
        };
        let Ok(w) = pencere.window().winit_window().await else {
            return;
        };
        let olcek = w.scale_factor();
        let yukle = |kenar: f64| {
            let k = (kenar * olcek).round() as u32;
            Icon::from_resource(crate::icon::EXE_SIMGESI, Some(PhysicalSize::new(k, k))).ok()
        };
        w.set_window_icon(yukle(16.0));
        w.set_taskbar_icon(yukle(32.0));
    });
}

/// Çalışan ayar penceresini bulup öne getirir (aynı exe'ye ait, başlığı eşleşen pencere).
fn one_getir() {
    crate::winfront::bring_to_front(PENCERE_BASLIGI, None);
}
