//! Ayar penceresi (`apexpanel.exe --ui`): arka plan parçasından ayrı, Slint tabanlı süreç.
//! Arka plan parçası bu modüle hiç dokunmaz; pencere kapanınca süreç biter.

mod about_page;
mod battery_page;
mod bridge;
mod client;
#[cfg(any(debug_assertions, test))]
pub(crate) mod devopts;
mod filedlg;
mod keys;
mod keys_page;
mod model;
mod mouse_page;
mod overview_page;
mod profiles_page;
mod screen_page;
mod view;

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
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
};

slint::include_modules!();

/// Pencere başlığı; ikinci örnek var olan pencereyi bu başlıkla bulur.
/// Arka plan parçasının gizli pencere başlığı "ApexPanelHub" olduğundan çakışmaz.
pub(crate) const PENCERE_BASLIGI: &str = "ApexPanel";

/// Tek örnek kilidi: ayar süreci yaşadığı sürece (pencere kapandıktan sonraki kayıt dahil) durur.
const AYAR_KILIDI: &str = "Local\\ApexPanel-Ayar";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Bir ayar süreci (`--ui`) hâlâ çalışıyor mu?
pub(crate) fn running() -> bool {
    mutex_exists(AYAR_KILIDI)
}

fn mutex_exists(name: &str) -> bool {
    let name = wide(name);
    // SAFETY: ad sıfır sonlandırmalı; açılan tutamaç hemen kapatılır.
    unsafe {
        let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

/// Son düzenlemeden kayda dek beklenen süre.
const APPLY_DELAY: std::time::Duration = std::time::Duration::from_millis(600);
/// Kapanışta kaydın cevabı için en uzun bekleme.
pub(crate) const FLUSH_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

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
    /// Farede şu an etkin profil (son durum cevabına göre; arka plan yokken boş).
    active_profile: RefCell<String>,
    pending: RefCell<HashMap<u64, Done>>,
    next_id: Cell<u64>,
    /// Art arda gelen düzenlemeleri tek kayda indirir.
    debounce: slint::Timer,
    /// Geciktirmeyi son başlatan düzenleme.
    seen: RefCell<Option<crate::config::Config>>,
    /// Cevabı beklenen kayıt.
    inflight: RefCell<Option<crate::config::Config>>,
    /// Alt durum satırının kaynağı olan son uygulama durumu.
    apply: RefCell<view::Apply>,
    /// Kullanıcıya yönelik bilgi/hata bandı: (metin, hata mı, yeniden dene düğmesi).
    banner: RefCell<(String, bool, bool)>,
    /// Son durum cevabındaki hub hatası.
    hub_error: RefCell<Option<String>>,
    /// Kullanıcının "Kapat" ile susturduğu hub hatası.
    dismissed_hub: RefCell<Option<String>>,
    /// Son alınan hub durumu (yeniden uygulama ve Genel bakış için).
    last_status: RefCell<Option<StatusData>>,
    /// Son durum cevabından türetilen bağlantı görünümü (Genel bakış için).
    last_conn: RefCell<view::ConnView>,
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

    /// Bilgi/hata bandını gösterir (`error` kırmızımsı); boş metin bilgiyi temizler.
    pub fn info(&self, text: impl Into<String>, error: bool) {
        *self.banner.borrow_mut() = (text.into(), error, false);
        self.show_banner();
    }

    /// Yeniden dene düğmeli hata bandı gösterir.
    fn info_retry(&self, text: String) {
        *self.banner.borrow_mut() = (text, true, true);
        self.show_banner();
    }

    /// Bilgi/hata iletisi ve kapatılmamış hub hatasına göre üst bandı günceller.
    fn show_banner(&self) {
        let Some(w) = self.win.upgrade() else {
            return;
        };
        let v = {
            let (text, err, retry) = self.banner.borrow().clone();
            let hub = self.hub_error.borrow().clone();
            let dis = self.dismissed_hub.borrow().clone();
            view::banner_view(&text, err, retry, hub.as_deref(), dis.as_deref())
        };
        {
            let s = w.global::<ShellState>();
            s.set_banner_text(v.text.into());
            s.set_banner_kind(v.kind);
            s.set_banner_retry(v.retry);
        }
        self.refresh_status_bar();
    }

    /// Mevcut uygulama durumu ve bağlantı bilgisine göre alt durum satırını yazar.
    fn refresh_status_bar(&self) {
        let Some(w) = self.win.upgrade() else {
            return;
        };
        let detail_above = {
            let (text, err, retry) = self.banner.borrow().clone();
            let hub = self.hub_error.borrow().clone();
            let dis = self.dismissed_hub.borrow().clone();
            view::banner_view(&text, err, retry, hub.as_deref(), dis.as_deref()).kind == 2
        };
        let apply = self.apply.borrow().clone();
        let s = w.global::<ShellState>();
        let v = view::status_view(&apply, s.get_connected(), detail_above);
        s.set_status_text(v.text.into());
        s.set_status_kind(v.kind);
        s.set_status_actions(v.actions);
        s.set_status_save(v.save);
    }

    fn set_apply(&self, a: view::Apply) {
        *self.apply.borrow_mut() = a;
        self.refresh_status_bar();
    }

    /// Ekran değişikliği kaydedilmemişse onu korur; yoksa uygulama saatini döndürür.
    fn applied_or_unsaved(&self) -> view::Apply {
        let unsaved = {
            let st = self.state.borrow();
            st.screen_unsaved()
        };
        if unsaved {
            view::Apply::Unsaved
        } else {
            let now = crate::screen_store::local_now().0;
            view::Apply::Applied {
                hour: now.hour,
                minute: now.minute,
            }
        }
    }

    /// Ekran tuvali sürüklenirken/metin düzenlenirken `dirty` ve kaydedilmemiş durumunu eşitler.
    pub fn sync_screen_dirty(&self) {
        let (dirty, next_apply) = {
            let st = self.state.borrow();
            let current = self.apply.borrow();
            view::screen_sync(&st.cfg, &st.saved, &current, self.saving.get())
        };
        self.state.borrow_mut().dirty = dirty;
        if let Some(w) = self.win.upgrade() {
            w.global::<ShellState>().set_dirty(dirty);
        }
        if let Some(a) = next_apply {
            self.set_apply(a);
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
        win.global::<ShellState>().set_dirty(st.dirty);
        let names = st.profile_names();
        overview_page::refresh(
            &win,
            &st,
            self.last_status.borrow().as_ref(),
            &self.last_conn.borrow(),
        );
        mouse_page::refresh(&win, &names, &st.selected, st.profile());
        keys_page::refresh(&win, &names, &st.selected, st.profile());
        let active = self.active_profile.borrow();
        profiles_page::refresh(&win, &st, &active);
        let strip = view::profile_strip(&st.selected, &active).unwrap_or_default();
        win.global::<ShellState>().set_strip_text(strip.into());
        drop(active);
        // Profil yokken (fare henüz bağlanmadı) config boştur; kaydetmek yeni profilleri silerdi.
        let ready = self.loaded.get() && !st.cfg.profiles.is_empty();
        screen_page::refresh(self, &win, &st, ready);
        battery_page::refresh(&win, &st, ready);
        about_page::refresh(&win, &st);
        drop(st);
        self.schedule_apply(&win);
    }

    /// Kaydedilecek yeni bir değişiklik varsa geciktirmeyi yeniden başlatır.
    fn schedule_apply(&self, win: &AppWindow) {
        let next = self
            .state
            .borrow()
            .auto_save_config()
            .filter(|_| self.loaded.get());
        if next.is_none() {
            self.debounce.stop();
            self.seen.replace(None);
            if !self.saving.get() {
                let (dirty, screen_unsaved) = {
                    let mut st = self.state.borrow_mut();
                    st.dirty = st.cfg != st.saved;
                    (st.dirty, st.screen_unsaved())
                };
                win.global::<ShellState>().set_dirty(dirty);
                if screen_unsaved {
                    self.set_apply(view::Apply::Unsaved);
                } else if !matches!(*self.apply.borrow(), view::Apply::Applied { .. }) {
                    self.set_apply(view::Apply::Idle);
                }
            }
            return;
        }
        if *self.seen.borrow() == next {
            return;
        }
        self.seen.replace(next);
        self.set_apply(view::Apply::Pending);
        self.debounce
            .start(slint::TimerMode::SingleShot, APPLY_DELAY, || {
                if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
                    sh.auto_save();
                }
            });
    }

    /// Config şu an kaydedilemiyorsa nedeni.
    fn blocked(&self) -> Option<String> {
        let st = self.state.borrow();
        if st.cfg.profiles.is_empty() {
            return Some(
                "Henüz profil yok (fare bağlanınca oluşur); kaydedilirse profiller silinirdi."
                    .into(),
            );
        }
        st.cfg
            .profiles
            .iter()
            .filter_map(|p| keys::parse_codes(&p.keys))
            .find_map(|c| keys::validate(&c).err())
    }

    /// Geciktirme doldu: ekran dışındaki değişiklikleri kaydeder. Kayıt sürüyorsa bitince
    /// `schedule_apply` yeniden başlatır.
    fn auto_save(self: &Rc<Self>) {
        if self.saving.get() {
            return;
        }
        let Some(sent) = self.state.borrow().auto_save_config() else {
            return;
        };
        if let Some(why) = self.blocked() {
            self.set_apply(view::Apply::Blocked(why));
            return;
        }
        let original = sent.clone();
        self.store(
            sent,
            move |st, returned| st.apply_auto_saved(&original, returned),
            |_, _| {},
        );
    }

    /// Başarısız uygulamayı ya da hub hatasını yeniden dener (ekranı/flash'ı yazmaz).
    fn retry(self: &Rc<Self>) {
        if self.saving.get() {
            return;
        }
        let (has_auto_save, screen_unsaved, hub_error) = {
            let st = self.state.borrow();
            (
                st.auto_save_config().is_some(),
                st.screen_unsaved(),
                self.hub_error
                    .borrow()
                    .as_deref()
                    .is_some_and(|e| !e.is_empty()),
            )
        };
        match view::retry_action(has_auto_save, screen_unsaved, hub_error) {
            view::RetryAction::AutoSave => {
                self.seen.replace(None);
                self.auto_save();
            }
            view::RetryAction::Save => self.save(),
            view::RetryAction::ApplyProfile => {
                let profile = {
                    let last = self.last_status.borrow();
                    last.as_ref()
                        .map(|s| s.active_profile.clone())
                        .filter(|n| !n.is_empty())
                        .or_else(|| {
                            let st = self.state.borrow();
                            (!st.cfg.default_profile.is_empty())
                                .then(|| st.cfg.default_profile.clone())
                        })
                };
                if let Some(name) = profile {
                    self.set_apply(view::Apply::Pending);
                    self.request(PipeRequest::ApplyProfile { name }, |sh, res| {
                        match Shell::ok_data(res) {
                            Ok(_) => {
                                sh.info("", false);
                                sh.set_apply(sh.applied_or_unsaved());
                            }
                            Err(e) => {
                                sh.set_apply(view::Apply::Failed);
                                sh.info_retry(format!("Uygulanamadı: {e}"));
                            }
                        }
                    });
                }
            }
            view::RetryAction::None => {}
        }
    }

    /// Pencere kapandı: bekleyen değişikliği gönderir ve süren kaydın bitmesini bekler. Olay
    /// döngüsü durduğu için cevap köprü iş parçacığından doğrudan alınır.
    fn flush(&self) {
        let pending = self
            .state
            .borrow()
            .flush_config(self.inflight.borrow().as_ref())
            .filter(|_| self.loaded.get() && self.blocked().is_none());
        let req = match pending {
            Some(config) => PipeRequest::SetConfig {
                config: Box::new(config),
            },
            // Köprü sırayla çalışır: bunun cevabı gelince süren kayıt da bitmiştir.
            None if self.saving.get() => PipeRequest::Status,
            None => return,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.bridge.send(req, move |_| {
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(FLUSH_WAIT);
    }

    fn handle_status(self: &Rc<Self>, r: Result<StatusData, ClientError>) {
        let running = r.is_ok();
        let cv = view::conn_view(&r);
        // Fare bağlı değilken ya da çakışma varken etkin profil işareti gösterilmez.
        let active = r
            .as_ref()
            .ok()
            .filter(|s| s.connected && !s.driver_conflict)
            .map(|s| s.active_profile.clone())
            .unwrap_or_default();
        let hub_err = r
            .as_ref()
            .ok()
            .and_then(|s| s.last_error.clone())
            .filter(|e| !e.is_empty());

        *self.last_status.borrow_mut() = r.as_ref().ok().cloned();
        *self.last_conn.borrow_mut() = cv.clone();
        self.background_running.set(running);

        let hub_changed = {
            let current = self.hub_error.borrow();
            *current != hub_err
        };
        let dismissed = {
            let current = self.dismissed_hub.borrow().clone();
            view::dismissed_hub_after(hub_changed, current)
        };
        *self.dismissed_hub.borrow_mut() = dismissed;
        if hub_changed {
            *self.hub_error.borrow_mut() = hub_err;
        }

        if let Some(w) = self.win.upgrade() {
            let s = w.global::<ShellState>();
            s.set_connected(cv.connected);
            s.set_stand(cv.stand);
            s.set_background_running(running);
            s.set_conn_title(cv.title.as_str().into());
            s.set_conn_detail(cv.detail.as_str().into());
            s.set_active_profile(active.as_str().into());
            let st = r.as_ref().ok();
            s.set_driver_conflict(st.is_some_and(|s| s.driver_conflict));
            s.set_driver_leftover(st.is_some_and(|s| s.driver_leftover));
            let edit = self.state.borrow();
            overview_page::refresh(&w, &edit, st, &cv);
            about_page::refresh(&w, &edit);
        }
        self.refresh_status_bar();
        if hub_changed {
            self.show_banner();
        }

        let changed = {
            let current = self.active_profile.borrow();
            current.as_str() != active.as_str()
        };
        if changed {
            *self.active_profile.borrow_mut() = active;
            if let Some(w) = self.win.upgrade() {
                let st = self.state.borrow();
                let act = self.active_profile.borrow();
                profiles_page::refresh(&w, &st, &act);
                let strip = view::profile_strip(&st.selected, &act).unwrap_or_default();
                w.global::<ShellState>().set_strip_text(strip.into());
            }
        }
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
        if self.saving.get() {
            return;
        }
        let dirty = {
            let st = self.state.borrow();
            st.dirty
        };
        if !dirty {
            return;
        }
        if let Some(why) = self.blocked() {
            self.set_apply(view::Apply::Blocked(why.clone()));
            self.info(why, true);
            return;
        }
        self.debounce.stop();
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
        let profiles_empty = {
            let st = self.state.borrow();
            st.saved.profiles.is_empty()
        };
        let refuse = if self.saving.get() {
            Some("Kayıt sürüyor; bitince yeniden deneyin.")
        } else if profiles_empty {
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
        self.inflight.replace(Some(sent.clone()));
        self.set_apply(view::Apply::Pending);
        self.request(
            PipeRequest::SetConfig {
                config: Box::new(sent),
            },
            move |sh, res| {
                sh.saving.set(false);
                let sent = sh.inflight.take();
                sh.save_gen.set(sh.save_gen.get() + 1);
                let mut ok = false;
                match Shell::ok_data(res) {
                    Err(e) => {
                        let text = format!("Kaydedilemedi: {e}");
                        sh.set_apply(view::Apply::Failed);
                        sh.info_retry(text);
                        // Arada yeni düzenleme yapıldıysa o da gönderilir; aynısı yinelenmez.
                        let has_unsent = {
                            let st = sh.state.borrow();
                            sent.as_ref().is_some_and(|s| st.has_unsent(s))
                        };
                        if has_unsent {
                            sh.seen.replace(None);
                            sh.refresh_all();
                        }
                    }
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
                                sh.seen.replace(None);
                                sh.set_apply(sh.applied_or_unsaved());
                                sh.refresh_all();
                                let next_banner = {
                                    let current = sh.banner.borrow();
                                    view::banner_after_save(&current, &warnings)
                                };
                                if let Some(next) = next_banner {
                                    *sh.banner.borrow_mut() = next;
                                    sh.show_banner();
                                }
                                ok = true;
                            }
                            None => {
                                sh.set_apply(view::Apply::Failed);
                                sh.info_retry("Kaydedildi ama cevap çözülemedi.".into());
                            }
                        }
                    }
                }
                then(sh, ok);
            },
        );
    }

    fn install(self: &Rc<Self>, win: &AppWindow) {
        let s = win.global::<ShellState>();
        s.set_version(env!("CARGO_PKG_VERSION").into());

        let sh = self.clone();
        s.on_save_clicked(move || sh.save());
        let sh = self.clone();
        s.on_retry_clicked(move || sh.retry());
        let sh = self.clone();
        s.on_revert_clicked(move || {
            sh.state.borrow_mut().revert();
            sh.reset_transient();
            sh.info("", false);
            sh.set_apply(view::Apply::Idle);
            sh.refresh_all();
        });
        let sh = self.clone();
        s.on_kill_helper_clicked(move || {
            sh.request(PipeRequest::KillHelper, |sh, res| {
                if let Err(e) = Shell::ok_data(res) {
                    sh.info(e, true);
                }
            });
        });
        let sh = self.clone();
        s.on_banner_dismissed(move || {
            let text_empty = {
                let banner = sh.banner.borrow();
                banner.0.is_empty()
            };
            if text_empty {
                let hub = sh.hub_error.borrow().clone();
                *sh.dismissed_hub.borrow_mut() = hub;
            } else {
                *sh.banner.borrow_mut() = (String::new(), false, false);
            }
            sh.show_banner();
        });
        let sh = self.clone();
        s.on_strip_activate(move || {
            let sel = sh.state.borrow().selected.clone();
            if !sel.is_empty() {
                profiles_page::apply_profile(&sh, sel);
            }
        });
    }
}

/// Ayar penceresini çalıştırır; çıkış kodunu döndürür.
pub fn run() -> i32 {
    let name = wide(AYAR_KILIDI);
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

    apply_fonts(&pencere.global::<Theme>());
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
        active_profile: RefCell::new(String::new()),
        pending: RefCell::new(HashMap::new()),
        next_id: Cell::new(0),
        debounce: Default::default(),
        seen: RefCell::new(None),
        inflight: RefCell::new(None),
        apply: RefCell::new(view::Apply::Idle),
        banner: RefCell::new((String::new(), false, false)),
        hub_error: RefCell::new(None),
        dismissed_hub: RefCell::new(None),
        last_status: RefCell::new(None),
        last_conn: RefCell::new(view::conn_view(&Err(ClientError::NoServer))),
        screen: Default::default(),
    });
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    shell.install(&pencere);
    overview_page::install(&shell, &pencere);
    mouse_page::install(&shell, &pencere);
    keys_page::install(&shell, &pencere);
    profiles_page::install(&shell, &pencere);
    screen_page::install(&shell, &pencere);
    battery_page::install(&shell, &pencere);
    about_page::install(&shell, &pencere);
    shell.refresh_all();

    #[cfg(debug_assertions)]
    {
        let args: Vec<String> = std::env::args().collect();
        let opts = devopts::parse(&args);
        if let Some(page) = opts.page {
            pencere.global::<ShellState>().set_page(page);
        }
        if let Some(dark) = opts.dark {
            pencere
                .global::<Theme>()
                .set_force_scheme(if dark { 2 } else { 1 });
        }
        if let Some((w, h)) = opts.size {
            pencere
                .window()
                .set_size(slint::LogicalSize::new(w as f32, h as f32));
        }
    }

    // İlk durum ve config yoklamayı beklemeden istenir (yoklama 1 sn sonra başlar).
    shell.request(PipeRequest::Status, |sh, res| {
        sh.handle_status(bridge::status_from(res));
    });
    shell.load_config();

    let ok = pencere.run().is_ok();
    shell.flush();
    // Pencere kapanınca süreç hemen biter: köprüyü beklemek (süren bir boru isteği 120 sn'ye kadar
    // sürebilir) süreci ve tek örnek kilidini görünmez biçimde açık tutardı. Çıkışta işletim sistemi
    // iş parçacığını, boruyu ve mutex'i serbest bırakır.
    std::process::exit(i32::from(!ok));
}

/// Yazı tipi ailelerini sistemde olana göre seçer: (gövde, başlık, simge).
/// Windows 11'de "Segoe UI Variable" (`SegUIVar.ttf`) ve "Segoe Fluent Icons" (`SegoeIcons.ttf`)
/// vardır; Windows 10'da "Segoe UI" ve "Segoe MDL2 Assets" (kod noktaları aynı) kullanılır.
pub(crate) fn font_families(
    fonts_dir: &std::path::Path,
) -> (&'static str, &'static str, &'static str) {
    let (text, display) = if fonts_dir.join("SegUIVar.ttf").exists() {
        ("Segoe UI Variable Text", "Segoe UI Variable Display")
    } else {
        ("Segoe UI", "Segoe UI")
    };
    let icon = if fonts_dir.join("SegoeIcons.ttf").exists() {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    };
    (text, display, icon)
}

/// `Theme` yazı tiplerini sistemdeki yazı tiplerine göre ayarlar.
pub(crate) fn apply_fonts(tema: &Theme<'_>) {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let (text, display, icon) = font_families(&std::path::Path::new(&windows).join("Fonts"));
    tema.set_font_text(text.into());
    tema.set_font_display(display.into());
    tema.set_icon_font(icon.into());
}

/// Başlık çubuğu ve görev çubuğu simgesini exe kaynağından verir. winit penceresi olay döngüsü
/// başlayınca oluştuğundan beklenir.
pub(crate) fn pencere_simgesi<W: ComponentHandle + 'static>(pencere: &W) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_families_fall_back_when_files_missing() {
        let dir = std::env::temp_dir().join(format!("apx-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(font_families(&dir), ("Segoe UI", "Segoe UI", "Segoe MDL2 Assets"));
        std::fs::write(dir.join("SegUIVar.ttf"), b"").unwrap();
        std::fs::write(dir.join("SegoeIcons.ttf"), b"").unwrap();
        assert_eq!(
            font_families(&dir),
            ("Segoe UI Variable Text", "Segoe UI Variable Display", "Segoe Fluent Icons")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mutex_exists_only_while_held() {
        let name = format!("Local\\ApexPanel-Test-{}", std::process::id());
        assert!(!mutex_exists(&name));
        let w = wide(&name);
        // SAFETY: ad sıfır sonlandırmalı; tutamaç aşağıda kapatılır.
        let h = unsafe { CreateMutexW(null(), 0, w.as_ptr()) };
        assert!(mutex_exists(&name));
        // SAFETY: az önce oluşturulan tutamaç.
        unsafe { CloseHandle(h) };
        assert!(!mutex_exists(&name));
    }
}
