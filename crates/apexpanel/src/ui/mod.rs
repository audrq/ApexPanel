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

use crate::ipc::{PipeRequest, PipeResponse, StatusData, PIPE_NAME};
use bridge::Bridge;
use client::ClientError;
use model::EditState;
use slint::{ComponentHandle, Weak};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::null;
use std::rc::Rc;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

slint::include_modules!();

/// Pencere başlığı; ikinci örnek var olan pencereyi bu başlıkla bulur.
/// Arka plan parçasının gizli pencere başlığı "ApexPanelHub" olduğundan çakışmaz.
const PENCERE_BASLIGI: &str = "ApexPanel";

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
    /// Arka plan parçasının çalışıp çalışmadığı (son durum cevabına göre).
    background_running: Cell<bool>,
    pending: RefCell<HashMap<u64, Done>>,
    next_id: Cell<u64>,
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
        battery_page::refresh(&win, &st, self.loaded.get());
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
        if running {
            self.load_config();
        }
    }

    /// Config henüz alınmadıysa `get_config` ister (açılışta ve arka plan geç gelirse).
    fn load_config(self: &Rc<Self>) {
        if self.loaded.get() || self.loading.get() {
            return;
        }
        self.loading.set(true);
        self.request(PipeRequest::GetConfig, |sh, res| {
            sh.loading.set(false);
            let missing = matches!(res, Err(ClientError::NoServer));
            match Shell::ok_data(res).and_then(|d| {
                serde_json::from_value(d).map_err(|e| format!("Ayarlar çözülemedi: {e}"))
            }) {
                Ok(cfg) => {
                    *sh.state.borrow_mut() = EditState::new(cfg);
                    sh.loaded.set(true);
                    sh.refresh_all();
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
        let sent = self.state.borrow().cfg.clone();
        self.saving.set(true);
        if let Some(w) = self.win.upgrade() {
            w.set_saving(true);
        }
        self.request(
            PipeRequest::SetConfig {
                config: Box::new(sent.clone()),
            },
            move |sh, res| {
                sh.saving.set(false);
                if let Some(w) = sh.win.upgrade() {
                    w.set_saving(false);
                }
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
                                sh.state.borrow_mut().apply_saved(&sent, returned);
                                sh.refresh_all();
                                if warnings.is_empty() {
                                    sh.info("Kaydedildi ve uygulandı.", false);
                                } else {
                                    sh.info(format!("Kaydedildi. {}", warnings.join(" · ")), false);
                                }
                            }
                            None => sh.info("Kaydedildi ama cevap çözülemedi.", true),
                        }
                    }
                }
            },
        );
    }

    fn install(self: &Rc<Self>, win: &AppWindow) {
        let sh = self.clone();
        win.on_save_clicked(move || sh.save());
        let sh = self.clone();
        win.on_revert_clicked(move || {
            sh.state.borrow_mut().revert();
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
        background_running: Cell::new(false),
        pending: RefCell::new(HashMap::new()),
        next_id: Cell::new(0),
    });
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    shell.install(&pencere);
    mouse_page::install(&shell, &pencere);
    keys_page::install(&shell, &pencere);
    profiles_page::install(&shell, &pencere);
    battery_page::install(&shell, &pencere);
    about_page::install(&shell, &pencere);
    shell.refresh_all();

    // İlk durum ve config yoklamayı beklemeden istenir (yoklama 1 sn sonra başlar).
    shell.request(PipeRequest::Status, |sh, res| {
        let st = Shell::ok_data(res)
            .and_then(|d| serde_json::from_value(d).map_err(|e| format!("Beklenmeyen cevap: {e}")))
            .map_err(ClientError::Protocol);
        sh.handle_status(st);
    });
    shell.load_config();

    let ok = pencere.run().is_ok();
    // Köprüyü pencereyle birlikte kapat (iş parçacığı beklenir).
    SHELL.with(|s| s.borrow_mut().take());
    drop(shell);
    drop(pencere);
    i32::from(!ok)
}

/// Çalışan ayar penceresini bulup öne getirir.
fn one_getir() {
    let baslik = wide(PENCERE_BASLIGI);
    // SAFETY: başlık sıfır sonlandırmalı; dönen tutamaç yalnızca bu çağrılarda kullanılır.
    unsafe {
        let hwnd = FindWindowW(null(), baslik.as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
}
