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
pub(crate) mod model;
mod mouse_page;
mod overview_page;
mod profiles_page;
mod screen_page;
mod view;
mod winsize;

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
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenMutexW, TerminateProcess, SYNCHRONIZATION_SYNCHRONIZE,
};

slint::include_modules!();

/// Pencere başlığı; ikinci örnek var olan pencereyi bu başlıkla bulur.
/// Arka plan parçasının gizli pencere başlığı "ApexPanelHub" olduğundan çakışmaz.
pub(crate) const PENCERE_BASLIGI: &str = "ApexPanel";

/// Tek örnek kilidi: ayar süreci yaşadığı sürece (pencere kapandıktan sonraki kayıt dahil) durur.
const AYAR_KILIDI: &str = "Local\\ApexPanel-Ayar";

use crate::wide;

/// `VecModel<T>` içeriğini yalnızca değişen satırlara dokunarak eşitler.
pub(super) fn sync_model<T: Clone + PartialEq + 'static>(
    model: slint::ModelRc<T>,
    items: &[T],
) {
    use slint::Model;
    let Some(vm) = model.as_any().downcast_ref::<slint::VecModel<T>>() else {
        return;
    };
    for (i, item) in items.iter().enumerate() {
        if i >= vm.row_count() {
            vm.push(item.clone());
        } else if vm.row_data(i).as_ref() != Some(item) {
            vm.set_row_data(i, item.clone());
        }
    }
    while vm.row_count() > items.len() {
        vm.remove(vm.row_count() - 1);
    }
}

/// Sayfa başlığındaki profil açılır listesini (yerelleştirilmiş gösterim adlarıyla) ve seçili sırasını eşitler.
pub(super) fn sync_profile_list(
    current_model: slint::ModelRc<slint::SharedString>,
    set_model: impl FnOnce(slint::ModelRc<slint::SharedString>),
    set_index: impl FnOnce(i32),
    raw_names: &[String],
    selected_raw: &str,
) {
    use slint::Model;
    let shared: Vec<slint::SharedString> = raw_names
        .iter()
        .map(|n| crate::i18n::display_profile_name(n, raw_names).into())
        .collect();
    let current: Vec<slint::SharedString> = current_model.iter().collect();
    if current != shared {
        set_model(slint::ModelRc::new(slint::VecModel::from(shared)));
    }
    set_index(
        raw_names
            .iter()
            .position(|n| n == selected_raw)
            .map_or(-1, |i| i as i32),
    );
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
    /// Son durum sorgusu hatayla sonuçlandı mı (Ok'a dönüşte ekran durumunu hemen eşitlemek için).
    status_failed: Cell<bool>,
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
    /// Odaktaki `SpinBox`ta yazılı henüz kesinleşmemiş geçerli sayı (sayfa geçişi/kapanış için).
    pending_spin: RefCell<Option<model::PendingSpin>>,
    /// Bildirimler sayfasındaki "Yeni eşik (%)" kutusunun henüz kesinleşmemiş değeri.
    pending_threshold: Cell<Option<i32>>,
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
            Ok(r) if !r.ok => Err(r.error.unwrap_or_else(|| {
                crate::i18n::pick("unknown error", "未知错误", "bilinmeyen hata").into()
            })),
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

    /// Stand alıcısının bağlı olup olmadığı (son durum cevabına göre).
    pub(super) fn stand_connected(&self) -> bool {
        self.last_conn.borrow().stand
    }

    /// Odaktaki `SpinBox`ın yazdığı geçici metni kaydeder (yalnız aralıktaki geçerli tam sayı).
    pub(super) fn set_spin_draft(&self, target: model::SpinTarget, text: &str, min: i32, max: i32) {
        let mut slot = self.pending_spin.borrow_mut();
        match model::parse_spin_input(text, min, max) {
            Some(value) => *slot = Some(model::PendingSpin { target, value }),
            None if slot.as_ref().is_some_and(|p| p.target == target) => *slot = None,
            None => {}
        }
    }

    /// Aynı hedef kesinleştiğinde ya da sıfırlandığında bekleyen taslağı temizler.
    pub(super) fn clear_spin_if(&self, target: &model::SpinTarget) {
        let mut slot = self.pending_spin.borrow_mut();
        if slot.as_ref().is_some_and(|p| p.target == *target) {
            *slot = None;
        }
    }

    pub(super) fn set_pending_threshold(&self, text: &str) {
        self.pending_threshold
            .set(model::parse_spin_input(text, 1, 100));
    }

    pub(super) fn clear_pending_threshold(&self) {
        self.pending_threshold.set(None);
    }

    /// Bekleyen `SpinBox` taslağını `EditState`'e işler (arayüz yenilemesi yapmadan).
    fn apply_pending_spin(&self) -> bool {
        if let Some(v) = self.pending_threshold.take() {
            if let Some(w) = self.win.upgrade() {
                w.global::<BatteryState>().set_new_threshold(v);
            }
        }
        let Some(pending) = self.pending_spin.borrow_mut().take() else {
            return false;
        };
        pending.apply(&mut self.state.borrow_mut())
    }

    /// Bekleyen `SpinBox` taslağını uygular ve değişiklik olduysa arayüzü yeniler.
    pub(super) fn commit_pending_spin(&self) -> bool {
        let changed = self.apply_pending_spin();
        if changed {
            self.refresh_all();
        }
        changed
    }

    /// Bekleyen tüm `SpinBox` taslaklarını atar ve açık kutuları mevcut değerine döndürür.
    pub(super) fn reset_spin_inputs(&self) {
        self.pending_spin.borrow_mut().take();
        self.pending_threshold.set(None);
        if let Some(w) = self.win.upgrade() {
            let bus = w.global::<SpinBoxBus>();
            bus.set_reset_seq(bus.get_reset_seq().wrapping_add(1));
        }
    }

    /// Düzenlenen profili değiştirir (Fare, Tuşlar ve Profiller sayfalarının ortak seçicisi). Açık
    /// profil kutusu (sil/kopyala/yeniden adlandır) kapanır, tuş sayfasının geçici durumu sıfırlanır.
    pub fn select_profile(&self, index: i32) {
        self.commit_pending_spin();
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

    /// Pencereyi yeniden açmadan dili, gömülü Slint çevirilerini ve CJK yazı tipini anında uygular.
    pub fn apply_locale(&self, loc: crate::i18n::Locale) {
        crate::i18n::set_global_locale(loc);
        let _ = slint::select_bundled_translation(loc.slint_code());
        if let Some(w) = self.win.upgrade() {
            apply_fonts_for(&w.global::<Theme>(), loc);
            keys_page::refresh_static_lists(&w);
        }
        let status_res = match self.last_status.borrow().clone() {
            Some(st) => Ok(st),
            None => Err(ClientError::NoServer),
        };
        let cv = view::conn_view(&status_res);
        if let Some(w) = self.win.upgrade() {
            let s = w.global::<ShellState>();
            s.set_conn_title(cv.title.as_str().into());
            s.set_conn_detail(cv.detail.as_str().into());
        }
        *self.last_conn.borrow_mut() = cv;
        self.refresh_status_bar();
        self.show_banner();
    }

    /// Kullanıcının dil seçimini kaydedilecek duruma yazar ve arayüzü anında yeniler.
    pub fn select_language(&self, pref: crate::i18n::LanguagePref) {
        self.state.borrow_mut().set_language(pref);
        self.apply_locale(pref.resolve());
        self.refresh_all();
    }

    /// Düzenlenen profil ya da config yerine geçtiğinde geçersiz kalan arayüz durumları.
    fn reset_transient(&self) {
        self.reset_spin_inputs();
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
        let loaded = self.loaded.get();
        win.global::<ShellState>().set_dirty(st.dirty);
        let names = st.profile_names();
        overview_page::refresh(
            &win,
            &st,
            self.last_status.borrow().as_ref(),
            &self.last_conn.borrow(),
            loaded,
        );
        mouse_page::refresh(&win, loaded, &names, &st.selected, st.profile());
        keys_page::refresh(&win, loaded, &names, &st.selected, st.profile());
        let active = self.active_profile.borrow();
        profiles_page::refresh(&win, &st, &active, loaded);
        let sel_disp = crate::i18n::display_profile_name(&st.selected, &names);
        let act_disp = if active.is_empty() {
            ""
        } else {
            crate::i18n::display_profile_name(&active, &names)
        };
        let strip = if st.selected == *active {
            None
        } else {
            view::profile_strip(sel_disp, act_disp)
        }
        .unwrap_or_default();
        win.global::<ShellState>().set_strip_text(strip.into());
        drop(active);
        screen_page::refresh(self, &win, &st, loaded);
        battery_page::refresh(&win, &st, loaded);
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
                                let msg = match crate::i18n::locale() {
                                    crate::i18n::Locale::En => format!("Could not apply: {e}"),
                                    crate::i18n::Locale::ZhCn => format!("无法应用：{e}"),
                                    crate::i18n::Locale::Tr => format!("Uygulanamadı: {e}"),
                                };
                                sh.info_retry(msg);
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
        reset_exit_deadline(std::time::Instant::now());
        self.apply_pending_spin();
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
        let recovered = match &r {
            Ok(_) => self.status_failed.replace(false),
            Err(_) => {
                self.status_failed.set(true);
                false
            }
        };
        if recovered {
            screen_page::begin_status_sync(self);
        }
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
            s.set_stand(cv.stand && !screen_page::awaiting_status(self));
            s.set_background_running(running);
            s.set_conn_title(cv.title.as_str().into());
            s.set_conn_detail(cv.detail.as_str().into());
            s.set_active_profile(active.as_str().into());
            let st = r.as_ref().ok();
            s.set_driver_conflict(st.is_some_and(|s| s.driver_conflict));
            s.set_driver_leftover(st.is_some_and(|s| s.driver_leftover));
            let edit = self.state.borrow();
            overview_page::refresh(&w, &edit, st, &cv, self.loaded.get());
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
                let names = st.profile_names();
                let act = self.active_profile.borrow();
                profiles_page::refresh(&w, &st, &act, self.loaded.get());
                let sel_disp = crate::i18n::display_profile_name(&st.selected, &names);
                let act_disp = if act.is_empty() {
                    ""
                } else {
                    crate::i18n::display_profile_name(&act, &names)
                };
                let strip = if st.selected == *act {
                    None
                } else {
                    view::profile_strip(sel_disp, act_disp)
                }
                .unwrap_or_default();
                w.global::<ShellState>().set_strip_text(strip.into());
            }
        }
        match &r {
            Ok(status) => screen_page::on_status(self, status, recovered),
            Err(e) if screen_page::is_connection_loss(e) => {
                screen_page::on_status_unavailable(self);
            }
            Err(_) => screen_page::sync_send(self),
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
                serde_json::from_value::<crate::config::Config>(d).map_err(|e| {
                    match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not parse settings: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法解析设置：{e}"),
                        crate::i18n::Locale::Tr => format!("Ayarlar çözülemedi: {e}"),
                    }
                })
            }) {
                Ok(cfg) => {
                    if sh.saving.get() || sh.save_gen.get() != gen {
                        return;
                    }
                    if !sh.loaded.get() {
                        let loc = cfg.language.resolve();
                        *sh.state.borrow_mut() = EditState::new(cfg);
                        sh.loaded.set(true);
                        sh.apply_locale(loc);
                        sh.refresh_all();
                    } else {
                        let loc = cfg.language.resolve();
                        let changed = sh.state.borrow_mut().sync_saved(cfg);
                        if changed {
                            sh.reset_transient();
                            sh.apply_locale(loc);
                            sh.refresh_all();
                        }
                    }
                }
                Err(_) if missing => {}
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not load settings: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法加载设置：{e}"),
                        crate::i18n::Locale::Tr => format!("Ayarlar yüklenemedi: {e}"),
                    };
                    sh.info(msg, true);
                }
            }
        });
    }

    fn save(self: &Rc<Self>) {
        if self.saving.get() {
            return;
        }
        self.commit_pending_spin();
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
        let refuse = if self.saving.get() {
            Some(crate::i18n::pick(
                "Save in progress; please try again in a moment.",
                "正在保存设置，请稍后再试。",
                "Kayıt sürüyor; bitince yeniden deneyin.",
            ))
        } else if !self.loaded.get() {
            Some(crate::i18n::pick(
                "Settings are not loaded yet; try again in a few seconds.",
                "设置尚未加载完成，请几秒后再试。",
                "Ayarlar henüz yüklenmedi; birkaç saniye içinde yeniden deneyin.",
            ))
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
                        let text = match crate::i18n::locale() {
                            crate::i18n::Locale::En => format!("Could not save: {e}"),
                            crate::i18n::Locale::ZhCn => format!("保存失败：{e}"),
                            crate::i18n::Locale::Tr => format!("Kaydedilemedi: {e}"),
                        };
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
                                sh.info_retry(
                                    crate::i18n::pick(
                                        "Saved, but response could not be parsed.",
                                        "已保存，但返回结果无法解析。",
                                        "Kaydedildi ama cevap çözülemedi.",
                                    )
                                    .into(),
                                );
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
        s.on_select_page(move |p| {
            sh.commit_pending_spin();
            if let Some(w) = sh.win.upgrade() {
                w.global::<ShellState>().set_page(p);
            }
        });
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

/// Kapanıştan sonra bekçinin flush'a tanıdığı ek süre.
pub(crate) const WATCHDOG_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
/// Pencere kapandıktan sonra kaydın bitmesi için tanınan toplam süre (hub ile ortak).
pub(crate) const SHUTDOWN_WAIT: std::time::Duration = FLUSH_WAIT.saturating_add(WATCHDOG_GRACE);
static WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);
static WATCHDOG_CODE: AtomicI32 = AtomicI32::new(0);
static WATCHDOG_DEADLINE: OnceLock<Mutex<std::time::Instant>> = OnceLock::new();

fn watchdog_deadline(now: std::time::Instant) -> std::time::Instant {
    now + SHUTDOWN_WAIT
}

#[derive(Debug, PartialEq, Eq)]
enum WatchdogStep {
    Sleep(std::time::Duration),
    Extend,
    Terminate,
}

fn watchdog_step(
    now: std::time::Instant,
    deadline: std::time::Instant,
    modal_open: bool,
) -> WatchdogStep {
    if now < deadline {
        WatchdogStep::Sleep(deadline - now)
    } else if modal_open {
        WatchdogStep::Extend
    } else {
        WatchdogStep::Terminate
    }
}

/// Bekçinin sonlanma zamanını `now + SHUTDOWN_WAIT` olacak biçimde ileri taşır.
fn reset_exit_deadline(now: std::time::Instant) {
    let deadline = watchdog_deadline(now);
    let lock = WATCHDOG_DEADLINE.get_or_init(|| Mutex::new(deadline));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if deadline > *guard {
        *guard = deadline;
    }
}

/// Pencere kapandıktan (close-requested ya da `run()` dönüşü) sonra sürecin
/// `SHUTDOWN_WAIT` içinde bitmesini garanti eder; takılırsa zorla sonlandırır.
/// Olay döngüsü dönünce ve flush başlayınca süre yeniden başlar; modal dosya iletişim
/// kutusu açıkken süre dolsa da süreç öldürülmez (kaydedilmemiş ayar kaybolmasın).
pub(crate) fn start_exit_watchdog(code: i32) {
    WATCHDOG_CODE.store(code, Ordering::SeqCst);
    reset_exit_deadline(std::time::Instant::now());
    if WATCHDOG_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("apexpanel-bekci".into())
        .spawn(move || loop {
            let now = std::time::Instant::now();
            let deadline = {
                let lock =
                    WATCHDOG_DEADLINE.get_or_init(|| Mutex::new(watchdog_deadline(now)));
                *lock.lock().unwrap_or_else(|e| e.into_inner())
            };
            match watchdog_step(now, deadline, filedlg::modal_open()) {
                WatchdogStep::Sleep(wait) => std::thread::sleep(wait),
                WatchdogStep::Extend => reset_exit_deadline(std::time::Instant::now()),
                WatchdogStep::Terminate => {
                    terminate_process(WATCHDOG_CODE.load(Ordering::SeqCst));
                }
            }
        });
}

/// DLL ayrılma kilidine takılmamak için süreci doğrudan sonlandırır.
fn terminate_process(code: i32) -> ! {
    // SAFETY: GetCurrentProcess sözde tutamaç döndürür; TerminateProcess süreci sonlandırır.
    unsafe {
        TerminateProcess(GetCurrentProcess(), code as u32);
    }
    std::process::exit(code);
}

/// Elle `--ui` açıldığında arka plan hizmeti (`Local\ApexPanel-Arka`) çalışmıyorsa yalın kipte
/// başlatır ve boru hazır olana dek kısa süre bekler (yalnız gerçek `--ui` sürecinde çağrılır).
fn ensure_hub_running() {
    if mutex_exists(crate::ARKA_KILIDI) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(&exe);
    if let Some(dir) = exe.parent().filter(|p| !p.as_os_str().is_empty()) {
        cmd.current_dir(dir);
    }
    if cmd.spawn().is_err() {
        return;
    }
    let pipe_wide = wide(PIPE_NAME);
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(1500) {
        // SAFETY: pipe_wide sıfır sonlandırmalıdır ve çağrı boyunca yaşar.
        if unsafe { windows_sys::Win32::System::Pipes::WaitNamedPipeW(pipe_wide.as_ptr(), 50) } != 0
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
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

    ensure_hub_running();

    let initial_loc = crate::config::Config::load(&crate::config::app_dir().join("config.toml"))
        .0
        .language
        .resolve();
    crate::i18n::set_global_locale(initial_loc);

    let pencere = match AppWindow::new() {
        Ok(p) => p,
        Err(_) => return 1,
    };

    let _ = slint::select_bundled_translation(initial_loc.slint_code());
    apply_fonts_for(&pencere.global::<Theme>(), initial_loc);
    pencere_simgesi(&pencere);
    winsize::apply(&pencere);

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
        status_failed: Cell::new(false),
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
        pending_spin: RefCell::new(None),
        pending_threshold: Cell::new(None),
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

    // Bu pencerede kapatma iptal edilmez: close-requested hem event loop'u bitirir hem
    // bekçiyi başlatır; pencere yalnızca gizlenip süreç takılı kalmaz.
    pencere.window().on_close_requested(|| {
        start_exit_watchdog(0);
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });

    let ok = pencere.run().is_ok();
    let code = i32::from(!ok);
    start_exit_watchdog(code);
    shell.flush();
    // Pencere kapanınca süreç hemen biter: köprüyü beklemek (süren bir boru isteği 120 sn'ye kadar
    // sürebilir) süreci ve tek örnek kilidini görünmez biçimde açık tutardı. Flush tamamlandıktan
    // sonra DLL ayrılma kilidine takılmamak için doğrudan sonlandırılır.
    terminate_process(code);
}

/// Yazı tipi ailelerini sistemde olana ve dile göre seçer: (gövde, başlık, simge).
/// Çince (`Locale::ZhCn`) seçildiğinde CJK glifleri için `Microsoft YaHei UI` (`msyh.ttc`/`msyh.ttf`)
/// yeğlenir; öteki dillerde Windows 11'de `Segoe UI Variable`, Windows 10'da `Segoe UI` kullanılır.
pub(crate) fn font_families_for_locale(
    fonts_dir: &std::path::Path,
    loc: crate::i18n::Locale,
) -> (&'static str, &'static str, &'static str) {
    let icon = if fonts_dir.join("SegoeIcons.ttf").exists() {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    };
    if loc == crate::i18n::Locale::ZhCn
        && (fonts_dir.join("msyh.ttc").exists() || fonts_dir.join("msyh.ttf").exists())
    {
        return ("Microsoft YaHei UI", "Microsoft YaHei UI", icon);
    }
    let (text, display) = if fonts_dir.join("SegUIVar.ttf").exists() {
        ("Segoe UI Variable Text", "Segoe UI Variable Display")
    } else {
        ("Segoe UI", "Segoe UI")
    };
    (text, display, icon)
}

#[cfg(test)]
pub(crate) fn font_families(
    fonts_dir: &std::path::Path,
) -> (&'static str, &'static str, &'static str) {
    font_families_for_locale(fonts_dir, crate::i18n::Locale::Tr)
}

/// `Theme` yazı tiplerini sistemdeki yazı tiplerine ve seçili dile göre ayarlar.
pub(crate) fn apply_fonts_for(tema: &Theme<'_>, loc: crate::i18n::Locale) {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let (text, display, icon) =
        font_families_for_locale(&std::path::Path::new(&windows).join("Fonts"), loc);
    tema.set_font_text(text.into());
    tema.set_font_display(display.into());
    tema.set_icon_font(icon.into());
}

#[cfg(test)]
pub(crate) fn apply_fonts(tema: &Theme<'_>) {
    apply_fonts_for(tema, crate::i18n::locale());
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

/// Ortak Slint yazılım çizicisi test platformu (`D6`): iş parçacığı başına yalıtımlı pencere tutar.
#[cfg(test)]
pub(super) mod test_platform {
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    thread_local! {
        pub static TEST_WIN: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
        static DEFAULT_SIZE: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((960, 640)) };
    }

    struct PlatformImpl;

    impl slint::platform::Platform for PlatformImpl {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            let (w, h) = DEFAULT_SIZE.with(std::cell::Cell::get);
            win.set_size(slint::PhysicalSize::new(w, h));
            TEST_WIN.with(|slot| *slot.borrow_mut() = Some(win.clone()));
            Ok(win)
        }
    }

    pub fn init() {
        DEFAULT_SIZE.with(|c| c.set((960, 640)));
        let _ = slint::platform::set_platform(Box::new(PlatformImpl));
    }

    pub fn init_with_size(w: u32, h: u32) {
        DEFAULT_SIZE.with(|c| c.set((w, h)));
        let _ = slint::platform::set_platform(Box::new(PlatformImpl));
    }

    pub fn render(buf: &mut [Rgb565Pixel], stride: usize) {
        slint::platform::update_timers_and_animations();
        TEST_WIN.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.draw_if_needed(|renderer| {
                    renderer.render(buf, stride);
                });
            }
        });
        slint::platform::update_timers_and_animations();
    }

    pub fn render_rgba(width: u32, height: u32) -> image::RgbaImage {
        let (w, h) = (width as usize, height as usize);
        let mut raw = vec![Rgb565Pixel(0); w * h];
        TEST_WIN.with(|win| {
            if let Some(sw) = win.borrow().as_ref() {
                sw.request_redraw();
            }
        });
        render(&mut raw, w);
        let mut img = image::RgbaImage::new(width, height);
        for (y, row) in raw.chunks_exact(w).enumerate() {
            for (x, px) in row.iter().enumerate() {
                let v = px.0;
                let r5 = ((v >> 11) & 0x1f) as u8;
                let g6 = ((v >> 5) & 0x3f) as u8;
                let b5 = (v & 0x1f) as u8;
                let r = (r5 << 3) | (r5 >> 2);
                let g = (g6 << 2) | (g6 >> 4);
                let b = (b5 << 3) | (b5 >> 2);
                img.put_pixel(x as u32, y as u32, image::Rgba([r, g, b, 255]));
            }
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::test_platform::{init as init_test_platform, render, TEST_WIN};
    use super::*;

    #[test]
    fn exit_watchdog_restarts_and_defers_while_modal_dialog_open() {
        let t0 = std::time::Instant::now();
        let d0 = watchdog_deadline(t0);
        assert_eq!(d0, t0 + SHUTDOWN_WAIT);
        assert!(SHUTDOWN_WAIT >= FLUSH_WAIT + WATCHDOG_GRACE);
        let t1 = t0 + FLUSH_WAIT;
        let d1 = watchdog_deadline(t1);
        assert!(d1 > d0, "flush başlayınca süre yeniden başlamalı");
        assert_eq!(
            watchdog_step(t0, d0, true),
            WatchdogStep::Sleep(d0 - t0)
        );
        assert_eq!(watchdog_step(d0, d0, true), WatchdogStep::Extend);
        assert_eq!(watchdog_step(d0, d0, false), WatchdogStep::Terminate);
    }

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
        std::fs::write(dir.join("msyh.ttc"), b"").unwrap();
        assert_eq!(
            font_families_for_locale(&dir, crate::i18n::Locale::ZhCn),
            ("Microsoft YaHei UI", "Microsoft YaHei UI", "Segoe Fluent Icons")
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

    fn pump() {
        thread_local! {
            static BUF: RefCell<Vec<slint::platform::software_renderer::Rgb565Pixel>> =
                RefCell::new(vec![slint::platform::software_renderer::Rgb565Pixel(0); 960 * 640]);
        }
        BUF.with(|b| render(&mut b.borrow_mut(), 960));
    }

    fn press_key(win: &AppWindow, key: slint::SharedString) {
        win.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.clone() });
        win.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key });
        pump();
    }

    fn type_text(win: &AppWindow, s: &str) {
        for ch in s.chars() {
            press_key(win, ch.into());
        }
    }

    #[test]
    fn slint_modal_esc_focus_trap_and_spinbox_regressions() {
        use slint::{Model, ModelRc, VecModel};

        init_test_platform();
        let win = AppWindow::new().unwrap();
        let win_weak = win.as_weak();
        win.global::<ShellState>().on_select_page(move |p| {
            if let Some(w) = win_weak.upgrade() {
                w.global::<ShellState>().set_page(p);
            }
        });
        win.show().unwrap();
        pump();

        // --- 1. Ekran Gelişmiş ve Silme onayı: Esc 2 -> 1 -> 0 ve Tab kaçışı yok ---
        win.global::<ShellState>().set_page(4);
        win.global::<ScreenState>().set_ready(true);
        win.global::<ShellState>().set_stand(true);
        pump();

        win.global::<ScreenState>().set_overlay(1);
        pump();

        // Çocuk denetime Tab ile geçip Esc'e basınca Gelişmiş kapanmalı.
        press_key(&win, slint::platform::Key::Tab.into());
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ScreenState>().get_overlay(), 0);

        // Silme onayından Esc önce Gelişmiş'e, ikinci Esc sayfaya dönmeli (Tab olmadan doğrudan!).
        win.global::<ScreenState>().set_overlay(2);
        pump();
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ScreenState>().get_overlay(), 1);
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ScreenState>().get_overlay(), 0);

        // Çocuk denetime Tab ile geçip Esc'e basınca da silme onayı -> Gelişmiş -> sayfa çalışmalı.
        win.global::<ScreenState>().set_overlay(2);
        pump();
        press_key(&win, slint::platform::Key::Tab.into());
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ScreenState>().get_overlay(), 1);
        press_key(&win, slint::platform::Key::Tab.into());
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ScreenState>().get_overlay(), 0);

        // Ekran penceresi açıkken Tab+Space kenar çubuğuna geçememeli.
        for mode in [1, 2] {
            for n in 1..=12 {
                win.global::<ShellState>().set_page(4);
                win.global::<ScreenState>().set_overlay(0);
                pump();
                win.global::<ScreenState>().set_overlay(mode);
                pump();
                for _ in 0..n {
                    press_key(&win, slint::platform::Key::Tab.into());
                }
                press_key(&win, slint::platform::Key::Space.into());
                assert_eq!(
                    win.global::<ShellState>().get_page(),
                    4,
                    "Ekran overlay={mode} Tab#{n} arka plana geçti"
                );
            }
        }
        win.global::<ScreenState>().set_overlay(0);
        pump();

        // --- 2. Ekran "Sil" düğmesi stand yokken etkin olmamalı ---
        let erased = Rc::new(Cell::new(false));
        let erased2 = erased.clone();
        win.global::<ScreenState>().on_erase(move || erased2.set(true));
        win.global::<ShellState>().set_stand(false);
        win.global::<ScreenState>().set_overlay(2);
        pump();
        for _ in 0..6 {
            press_key(&win, slint::platform::Key::Tab.into());
            press_key(&win, slint::platform::Key::Space.into());
            if win.global::<ScreenState>().get_overlay() != 2 {
                win.global::<ScreenState>().set_overlay(2);
                pump();
            }
        }
        assert!(!erased.get(), "stand yokken Sil düğmesi tetiklenmemeli");
        win.global::<ScreenState>().set_overlay(0);
        pump();

        // --- 3. Profiller iletişim penceresi: ilk odak metin kutusunda, Tab/Shift+Tab kaçmaz ---
        win.global::<ShellState>().set_page(3);
        win.global::<ProfilesState>().set_switch_delay(1234);
        win.global::<ProfilesState>().set_dialog_text("".into());
        win.global::<ProfilesState>().set_dialog_mode(1);
        pump();
        type_text(&win, "FPS");
        assert_eq!(
            win.global::<ProfilesState>().get_dialog_text().as_str(),
            "FPS",
            "metin kutusu ilk odağı almalı"
        );
        // Metin kutusu odaktayken Esc pencereyi kapatmalı.
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ProfilesState>().get_dialog_mode(), 0);
        // Sayfa durumu (girilen değer) korunmalı.
        assert_eq!(win.global::<ProfilesState>().get_switch_delay(), 1234);

        // Tekrar aç, Tab ve Shift+Tab arka plana kaçmamalı.
        win.global::<ProfilesState>().set_dialog_mode(1);
        pump();
        for key in [slint::platform::Key::Tab, slint::platform::Key::Backtab] {
            for _ in 0..12 {
                press_key(&win, key.into());
                press_key(&win, slint::platform::Key::Space.into());
                assert_eq!(
                    win.global::<ShellState>().get_page(),
                    3,
                    "Profiller penceresi açıkken arka plan tetiklendi"
                );
                if win.global::<ProfilesState>().get_dialog_mode() == 0 {
                    win.global::<ProfilesState>().set_dialog_mode(1);
                    pump();
                }
            }
        }
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ProfilesState>().get_dialog_mode(), 0);

        // Profil silme onayı (mode=4): doğrudan Esc kapatmalı.
        win.global::<ProfilesState>().set_dialog_mode(4);
        pump();
        press_key(&win, slint::platform::Key::Escape.into());
        assert_eq!(win.global::<ProfilesState>().get_dialog_mode(), 0);

        // --- 4. Yedekten geri yükle penceresi: doğrudan Esc kapatır, Tab kaçmaz ---
        win.global::<ShellState>().set_page(6);
        win.global::<AboutState>().set_restore_confirm(true);
        pump();
        press_key(&win, slint::platform::Key::Escape.into());
        assert!(!win.global::<AboutState>().get_restore_confirm());
        win.global::<AboutState>().set_restore_confirm(true);
        pump();
        for _ in 0..10 {
            press_key(&win, slint::platform::Key::Tab.into());
            press_key(&win, slint::platform::Key::Space.into());
            assert_eq!(
                win.global::<ShellState>().get_page(),
                6,
                "Yedek penceresi açıkken arka plan tetiklendi"
            );
            if !win.global::<AboutState>().get_restore_confirm() {
                win.global::<AboutState>().set_restore_confirm(true);
                pump();
            }
        }
        press_key(&win, slint::platform::Key::Escape.into());
        assert!(!win.global::<AboutState>().get_restore_confirm());
        pump();
        // Kapanınca arka plan kenar çubuğu Tab+Space ile yeniden çalışmalı.
        let mut bg_works = false;
        for _ in 0..10 {
            press_key(&win, slint::platform::Key::Tab.into());
            press_key(&win, slint::platform::Key::Space.into());
            if win.global::<ShellState>().get_page() != 6 {
                bg_works = true;
                break;
            }
        }
        assert!(bg_works, "pencere kapanınca arka plan yeniden çalışmalı");

        // --- 5. Fare DPI SpinBox: "1600" yazarken "160" -> "150" ezilmez, Enter/odak kaybında kesinleşir ---
        win.global::<ShellState>().set_page(1);
        let stages = Rc::new(VecModel::from(vec![StageRow {
            dpi: 800,
            pos: view::dpi_to_slider(800),
            slot_enabled: true,
        }]));
        let mg = win.global::<MouseState>();
        mg.set_ready(true);
        mg.set_stages(ModelRc::from(stages.clone()));
        let commits: Rc<RefCell<Vec<i32>>> = Rc::default();
        let drafts: Rc<RefCell<Vec<String>>> = Rc::default();
        let c2 = commits.clone();
        let st2 = stages.clone();
        mg.on_stage_changed(move |i, v| {
            c2.borrow_mut().push(v);
            let rounded = model::round_dpi(v.max(0) as u32);
            st2.set_row_data(
                i as usize,
                StageRow {
                    dpi: rounded as i32,
                    pos: view::dpi_to_slider(rounded),
                    slot_enabled: true,
                },
            );
        });
        let d2 = drafts.clone();
        mg.on_stage_draft(move |_i, t| d2.borrow_mut().push(t.to_string()));
        pump();

        // DPI SpinBox'a odaklanana kadar Tab ile ilerle (draft callback tetiklenince kutudayız).
        let mut found_spin = false;
        for _ in 0..20 {
            press_key(&win, slint::platform::Key::Tab.into());
            drafts.borrow_mut().clear();
            press_key(&win, slint::platform::Key::Backspace.into());
            if !drafts.borrow().is_empty() {
                found_spin = true;
                break;
            }
        }
        assert!(found_spin, "Fare sayfasında DPI SpinBox odağı alınamadı");

        // Kalan rakamları silip "1600" yaz: yazarken hiç commit olmamalı ("160" -> "150" ezilmemeli).
        for _ in 0..4 {
            press_key(&win, slint::platform::Key::Backspace.into());
        }
        type_text(&win, "160");
        assert!(
            commits.borrow().is_empty(),
            "160 yazılırken yuvarlama/commit yapılmamalı: {:?}",
            commits.borrow()
        );
        type_text(&win, "0");
        assert!(commits.borrow().is_empty());
        assert_eq!(drafts.borrow().last().map(String::as_str), Some("1600"));

        // Enter ile 1600 kesinleşir.
        press_key(&win, slint::platform::Key::Return.into());
        assert_eq!(*commits.borrow(), vec![1600]);
        assert_eq!(stages.row_data(0).unwrap().dpi, 1600);

        // Yukarı ok hemen +50 uygular.
        press_key(&win, slint::platform::Key::UpArrow.into());
        assert_eq!(*commits.borrow(), vec![1600, 1650]);
        assert_eq!(stages.row_data(0).unwrap().dpi, 1650);

        // "160" yazıp Tab ile odak çıkınca 150'ye yuvarlanır.
        for _ in 0..5 {
            press_key(&win, slint::platform::Key::Backspace.into());
        }
        type_text(&win, "160");
        assert_eq!(commits.borrow().len(), 2);
        press_key(&win, slint::platform::Key::Tab.into());
        assert_eq!(*commits.borrow(), vec![1600, 1650, 160]);
        assert_eq!(stages.row_data(0).unwrap().dpi, 150);
    }

    #[test]
    fn screen_erase_buttons_disabled_while_gif_computing() {
        init_test_platform();
        let win = AppWindow::new().unwrap();
        win.show().unwrap();
        pump();
        let page = win.global::<ShellState>();
        let g = win.global::<ScreenState>();
        page.set_page(4);
        g.set_ready(true);
        page.set_stand(true);
        g.set_gif_computing(true);

        let erased = Rc::new(Cell::new(false));
        let e2 = erased.clone();
        g.on_erase(move || e2.set(true));
        // Silme onayındaki "Sil" düğmesi gif hesaplanırken tetiklenmemeli.
        for n in 0..10 {
            g.set_overlay(2);
            pump();
            for _ in 0..n {
                press_key(&win, slint::platform::Key::Tab.into());
            }
            press_key(&win, slint::platform::Key::Space.into());
            assert!(!erased.get(), "gif hesaplanırken Sil tetiklendi (Tab#{n})");
        }
        // Gelişmiş'teki "Sil…" düğmesi de silme onayına geçirmemeli.
        for n in 0..20 {
            g.set_overlay(1);
            pump();
            for _ in 0..n {
                press_key(&win, slint::platform::Key::Tab.into());
            }
            press_key(&win, slint::platform::Key::Space.into());
            assert_ne!(
                g.get_overlay(),
                2,
                "gif hesaplanırken Sil… açıldı (Tab#{n})"
            );
        }
    }

    #[test]
    fn slint_screen_chip_hit_areas_and_grid_layout() {
        use slint::platform::software_renderer::Rgb565Pixel;
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::{LogicalPosition, Model, ModelRc, VecModel};

        const W: usize = 1046;
        const H: usize = 552;

        fn render_frame(buf: &mut [Rgb565Pixel]) {
            slint::platform::update_timers_and_animations();
            TEST_WIN.with(|w| {
                if let Some(win) = w.borrow().as_ref() {
                    win.draw_if_needed(|renderer| {
                        renderer.render(buf, W);
                    });
                }
            });
            slint::platform::update_timers_and_animations();
        }

        fn diff_bbox(
            a: &[Rgb565Pixel],
            b: &[Rgb565Pixel],
        ) -> Option<(usize, usize, usize, usize)> {
            let mut min_x = usize::MAX;
            let mut min_y = usize::MAX;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            for y in 0..H {
                let row = y * W;
                for x in 0..W {
                    if a[row + x] != b[row + x] {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            (min_x <= max_x).then_some((min_x, min_y, max_x, max_y))
        }

        fn click_at(win: &AppWindow, buf: &mut [Rgb565Pixel], x: f32, y: f32) {
            let pos = LogicalPosition::new(x, y);
            win.window()
                .dispatch_event(WindowEvent::PointerMoved { position: pos });
            render_frame(buf);
            win.window().dispatch_event(WindowEvent::PointerPressed {
                position: pos,
                button: PointerEventButton::Left,
            });
            win.window().dispatch_event(WindowEvent::PointerReleased {
                position: pos,
                button: PointerEventButton::Left,
            });
            render_frame(buf);
        }

        init_test_platform();
        let win = AppWindow::new().unwrap();
        TEST_WIN.with(|w| {
            if let Some(sw) = w.borrow().as_ref() {
                sw.set_size(slint::PhysicalSize::new(W as u32, H as u32));
            }
        });
        apply_fonts(&win.global::<Theme>());
        win.global::<Theme>().set_force_scheme(1);
        win.show().unwrap();

        let clicked: Rc<RefCell<Vec<i32>>> = Rc::default();
        let removed: Rc<RefCell<Vec<i32>>> = Rc::default();
        let c2 = clicked.clone();
        let r2 = removed.clone();
        let sg = win.global::<ScreenState>();
        sg.on_chip_clicked(move |i| c2.borrow_mut().push(i));
        sg.on_chip_removed(move |i| r2.borrow_mut().push(i));

        win.global::<ShellState>().set_page(4);
        sg.set_ready(true);
        sg.set_has_picture(true);
        sg.set_step2_enabled(true);
        sg.set_widget_index(-1);

        let on = Rc::new(VecModel::from(vec![false; 6]));
        let sel = Rc::new(VecModel::from(vec![false; 6]));
        sg.set_widget_on(ModelRc::from(on.clone()));
        sg.set_widget_selected(ModelRc::from(sel.clone()));

        let mut buf = vec![Rgb565Pixel(0); W * H];
        render_frame(&mut buf);

        // 6 çipin her birini sırayla ekleyip gerçek konum/boyutlarını piksel farkından ölç:
        // 3 sütun × 2 satır, eşit genişlik ve ekleme sırasında kıpırdama yok.
        let mut bboxes = [(0usize, 0usize, 0usize, 0usize); 6];
        for (i, slot) in bboxes.iter_mut().enumerate() {
            let before = buf.clone();
            on.set_row_data(i, true);
            render_frame(&mut buf);
            *slot = diff_bbox(&before, &buf)
                .unwrap_or_else(|| panic!("çip #{i} eklenince çizim değişmedi"));
        }

        let widths: Vec<usize> = bboxes.iter().map(|b| b.2 - b.0 + 1).collect();
        let heights: Vec<usize> = bboxes.iter().map(|b| b.3 - b.1 + 1).collect();
        let w0 = widths[0];
        for i in 0..6 {
            assert!(
                widths[i].abs_diff(w0) <= 1,
                "çip #{i} genişliği eşit değil: {widths:?}"
            );
            assert_eq!(heights[i], 36, "çip #{i} yüksekliği 36 px olmalı");
        }
        // 2 satır × 3 sütun hizası.
        assert_eq!(bboxes[0].1, bboxes[1].1);
        assert_eq!(bboxes[1].1, bboxes[2].1);
        assert_eq!(bboxes[3].1, bboxes[4].1);
        assert_eq!(bboxes[4].1, bboxes[5].1);
        assert!(bboxes[3].1 > bboxes[0].3, "2. satır 1. satırın altında olmalı");
        for col in 0..3 {
            assert_eq!(
                bboxes[col].0,
                bboxes[col + 3].0,
                "sütun {col} hizalı olmalı"
            );
        }

        // Çip 0'ı seçili yap: tüm çipler ekliyken konumu ilk eklendiği hâlle aynı kalmalı
        // (kenarlık rengi aynı Theme.accent kaldığı için 1 px içerisi değişir).
        let before_sel = buf.clone();
        sel.set_row_data(0, true);
        render_frame(&mut buf);
        let sel_bbox = diff_bbox(&before_sel, &buf).expect("çip 0 seçilince çizim değişmedi");
        assert_eq!(
            (sel_bbox.0 - 1, sel_bbox.1 - 1, sel_bbox.2 + 1, sel_bbox.3 + 1),
            bboxes[0],
            "çip 0 ekleme/seçme sırasında yer veya boy değiştirdi"
        );

        // Çip 1'i çıkarıp tekrar eklemek çip 0'ı veya çip 1'in kendi kutusunu oynatmamalı.
        let before_rm1 = buf.clone();
        on.set_row_data(1, false);
        render_frame(&mut buf);
        assert_eq!(
            diff_bbox(&before_rm1, &buf),
            Some(bboxes[1]),
            "çip 1 çıkarılınca başka çip veya kendi yeri oynamamalı"
        );

        let (x0, y0, x1, y1) = bboxes[0];
        let chip_w = x1 - x0 + 1;
        let chip_h = y1 - y0 + 1;
        let x_zone_w = chip_h; // Chip.x-w == Chip.h (36 px >= 32 px)
        assert!(x_zone_w >= 32);
        let x_zone_left = x1 + 1 - x_zone_w;

        let zone_cx = x_zone_left as f32 + x_zone_w as f32 / 2.0;
        let zone_cy = y0 as f32 + chip_h as f32 / 2.0;

        // Seçili çipte (düz accent zemin) sağdaki ✕ simgesinin gerçekten çizildiği pikselleri bul
        // (yuvarlak çip köşelerini dışlamak için merkez etrafında r<=13 dairesini tara).
        let fill = buf[(y0 + 3) * W + (x_zone_left + 4)];
        let mut gx0 = usize::MAX;
        let mut gy0 = usize::MAX;
        let mut gx1 = 0usize;
        let mut gy1 = 0usize;
        for y in y0..=y1 {
            for x in x_zone_left..=x1 {
                let dx = x as f32 + 0.5 - zone_cx;
                let dy = y as f32 + 0.5 - zone_cy;
                if dx * dx + dy * dy <= 13.0 * 13.0 && buf[y * W + x] != fill {
                    gx0 = gx0.min(x);
                    gy0 = gy0.min(y);
                    gx1 = gx1.max(x);
                    gy1 = gy1.max(y);
                }
            }
        }
        assert!(gx0 <= gx1, "görünen ✕ simgesi pikselleri bulunamadı");
        let icon_cx = (gx0 + gx1 + 1) as f32 / 2.0;
        let icon_cy = (gy0 + gy1 + 1) as f32 / 2.0;
        assert!(
            (icon_cx - zone_cx).abs() <= 2.5 && (icon_cy - zone_cy).abs() <= 2.5,
            "✕ simgesi ({icon_cx}, {icon_cy}) alanın merkezinde ({zone_cx}, {zone_cy}) değil"
        );

        // 1. Görünen ✕ merkezine tıklama: yalnız silme bir kez gelir, seçme gelmez.
        clicked.borrow_mut().clear();
        removed.borrow_mut().clear();
        click_at(&win, &mut buf, icon_cx, icon_cy);
        assert_eq!(*removed.borrow(), vec![0], "✕ merkezi silme tetiklemeli");
        assert!(clicked.borrow().is_empty(), "✕ merkezi seçme tetiklememeli");

        // 2. Çipin sol kısmına tıklama: sol uç, orta ve sınıra yakın noktada yalnız seçme gelir.
        let y_mid = zone_cy;
        for (name, px) in [
            ("sol kenar", x0 as f32 + 4.0),
            ("gövde ortası", (x0 + x_zone_left) as f32 / 2.0),
            ("sınırın hemen solu", x_zone_left as f32 - 1.5),
        ] {
            clicked.borrow_mut().clear();
            removed.borrow_mut().clear();
            click_at(&win, &mut buf, px, y_mid);
            assert_eq!(
                *clicked.borrow(),
                vec![0],
                "{name} ({px}, {y_mid}) seçme tetiklemeli (chip_w={chip_w})"
            );
            assert!(
                removed.borrow().is_empty(),
                "{name} ({px}, {y_mid}) silme tetiklememeli"
            );
        }

        // 3. ✕ alanının dört köşesine yakın noktalar ve sınırın hemen sağı da silmeli.
        for (name, px, py) in [
            ("sol üst", x_zone_left as f32 + 2.0, y0 as f32 + 2.0),
            ("sağ üst", x1 as f32 - 2.0, y0 as f32 + 2.0),
            ("sol alt", x_zone_left as f32 + 2.0, y1 as f32 - 2.0),
            ("sağ alt", x1 as f32 - 2.0, y1 as f32 - 2.0),
            ("sınırın hemen sağı", x_zone_left as f32 + 1.0, y_mid),
        ] {
            clicked.borrow_mut().clear();
            removed.borrow_mut().clear();
            click_at(&win, &mut buf, px, py);
            assert_eq!(
                *removed.borrow(),
                vec![0],
                "✕ {name} ({px}, {py}) silme tetiklemeli"
            );
            assert!(
                clicked.borrow().is_empty(),
                "✕ {name} ({px}, {py}) seçme tetiklememeli"
            );
        }
    }

    #[test]
    fn slint_screen_zoom_slider_layout_and_no_overflow() {
        use slint::platform::software_renderer::Rgb565Pixel;
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::{Image, LogicalPosition, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};

        const W: usize = 1046;
        const H: usize = 552;

        fn render_frame(buf: &mut [Rgb565Pixel]) {
            slint::platform::update_timers_and_animations();
            TEST_WIN.with(|w| {
                if let Some(win) = w.borrow().as_ref() {
                    win.draw_if_needed(|renderer| {
                        renderer.render(buf, W);
                    });
                }
            });
            slint::platform::update_timers_and_animations();
        }

        init_test_platform();
        let win = AppWindow::new().unwrap();
        TEST_WIN.with(|w| {
            if let Some(sw) = w.borrow().as_ref() {
                sw.set_size(slint::PhysicalSize::new(W as u32, H as u32));
            }
        });
        apply_fonts(&win.global::<Theme>());
        win.global::<Theme>().set_force_scheme(1);
        win.show().unwrap();

        let shell = win.global::<ShellState>();
        shell.set_page(4);
        shell.set_stand(true);
        shell.set_connected(true);
        shell.set_status_text("".into());

        let sg = win.global::<ScreenState>();
        sg.set_ready(true);
        sg.set_has_picture(true);
        sg.set_step2_enabled(true);
        sg.set_widget_index(-1);
        sg.set_widget_on(ModelRc::from(Rc::new(VecModel::from(vec![false; 6]))));
        sg.set_widget_selected(ModelRc::from(Rc::new(VecModel::from(vec![false; 6]))));
        let thumbs: Vec<ScreenThumb> = (0..6)
            .map(|i| ScreenThumb {
                label: format!("Y{i}").into(),
                image: Image::default(),
                present: false,
            })
            .collect();
        sg.set_thumbs(ModelRc::from(Rc::new(VecModel::from(thumbs))));
        // Beyaz 128×128 örnek resim: siyah dış çerçeve (#000000) netçe seçilir.
        let pic = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&vec![255u8; 128 * 128 * 3], 128, 128);
        sg.set_picture(Image::from_rgb8(pic));
        sg.set_picture_zoom(100.0);
        sg.set_send_tone(1);
        sg.set_send_text("Yuva 1 boş.".into());
        sg.set_confirm_text("".into());

        let zoom_cb: Rc<RefCell<Vec<f32>>> = Rc::default();
        let z2 = zoom_cb.clone();
        sg.on_picture_zoom_set(move |v| z2.borrow_mut().push(v));

        let mut buf_100 = vec![Rgb565Pixel(0); W * H];
        render_frame(&mut buf_100);

        // Siyah önizleme çerçevesinin (#000000) sınırlarını ölç (sol sütun x=200..520, y=50..360).
        let black = Rgb565Pixel(0);
        let (mut fx0, mut fy0, mut fx1, mut fy1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for y in 50..360 {
            for x in 200..520 {
                if buf_100[y * W + x] == black {
                    fx0 = fx0.min(x);
                    fy0 = fy0.min(y);
                    fx1 = fx1.max(x);
                    fy1 = fy1.max(y);
                }
            }
        }
        assert!(fx0 < fx1 && fy0 < fy1, "önizleme çerçevesi bulunamadı");
        let frame_w = fx1 - fx0 + 1;
        let frame_h = fy1 - fy0 + 1;
        assert_eq!(frame_w, frame_h, "önizleme çerçevesi kare olmalı");
        assert_eq!(frame_w, 240, "1046×552'de 224 px önizleme + 2×8 px çerçeve = 240 px");

        // %100 ve %400 arasında yakınlaştırma satırındaki (çerçevenin altındaki) piksel farkını ölç.
        // `ReusedBuffer` yalnız kirli bölgeyi yeniden boyar; önceki arabellek kopyalanıp sürdürülür.
        sg.set_picture_zoom(400.0);
        let mut buf_400 = buf_100.clone();
        render_frame(&mut buf_400);

        let scan_y0 = fy1 + 1;
        let scan_y1 = (fy1 + 96).min(H - 1);
        let mut changed_cols = vec![false; W];
        let mut diff_y0 = usize::MAX;
        let mut diff_y1 = 0usize;
        for y in scan_y0..=scan_y1 {
            for x in 200..600 {
                if buf_100[y * W + x] != buf_400[y * W + x] {
                    changed_cols[x] = true;
                    diff_y0 = diff_y0.min(y);
                    diff_y1 = diff_y1.max(y);
                }
            }
        }
        assert!(diff_y0 < diff_y1, "%100 → %400 arasında yakınlaştırma satırı değişmedi");

        // Değişen sütunları bitişik aralıklara böl: ilk aralık Slider, sonraki yüzde rakamı.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut x = 200;
        while x < 600 {
            if changed_cols[x] {
                let start = x;
                while x + 1 < 600 && changed_cols[x + 1] {
                    x += 1;
                }
                runs.push((start, x));
            }
            x += 1;
        }
        assert!(
            runs.len() >= 2,
            "Slider ile yüzde yazısı birbirinden ayrık olmalı (runs={runs:?})"
        );

        let (slider_x0, slider_x1) = runs[0];
        let slider_w = slider_x1 - slider_x0 + 1;
        assert!(
            slider_w >= 110,
            "Slider genişliği en az 110 px olmalı, ölçülen={slider_w} ({slider_x0}..={slider_x1})"
        );
        assert!(
            slider_x0 >= fx0 && slider_x1 <= fx1,
            "Slider ({slider_x0}..={slider_x1}) önizleme genişliği ({fx0}..={fx1}) içinde kalmalı"
        );

        // Slider topuzunun (%400'de en sağda) yüzde yazısıyla çakışmadığını doğrula:
        // topuzun hemen sağında saf zemin (Theme.bg) boşluğu olmalı ve yüzde yazısı onun sağında kalmalı.
        let bg = buf_400[(fy1 + 2) * W + fx0];
        let row_y0 = diff_y0;
        let row_y1 = diff_y1;
        let col_is_bg = |buf: &[Rgb565Pixel], cx: usize| {
            (row_y0..=row_y1).all(|y| buf[y * W + cx] == bg)
        };
        let mut gap_cols = 0usize;
        let mut cx = slider_x1 + 1;
        while cx <= fx1 && col_is_bg(&buf_400, cx) {
            gap_cols += 1;
            cx += 1;
        }
        assert!(
            gap_cols >= 4,
            "Slider topuzu (%400) ile yüzde yazısı arasında boşluk yok (gap={gap_cols} px, slider_x1={slider_x1})"
        );
        let pct_x0 = cx;
        let mut pct_x1 = 0usize;
        for col in pct_x0..=fx1 {
            if !col_is_bg(&buf_400, col) {
                pct_x1 = col;
            }
        }
        assert!(
            pct_x0 > slider_x1 && pct_x1 >= pct_x0 && pct_x1 <= fx1,
            "yüzde yazısı ({pct_x0}..={pct_x1}) topuzun sağında ve çerçeve ({fx0}..={fx1}) içinde olmalı"
        );
        // %100 ile %400 arasında sol etiket ("Yakınlaştır") hiç oynamamalı.
        for (col, &changed) in changed_cols.iter().enumerate().take(slider_x0).skip(fx0) {
            assert!(!changed, "Yakınlaştır etiketi x={col} konumunda oynadı");
        }

        // Üstteki satır ("Doldur | Tamamı" + düz "Ortala" düğmesi) önizleme çerçevesine ortalı olmalı.
        // Düz düğmenin sağında 6 px saydam iç boşluk olduğu için görünen sağ piksel 6 px içeride biter.
        let mut row_a_x0 = usize::MAX;
        let mut row_a_x1 = 0usize;
        for y in (fy1 + 1)..row_y0 {
            for col in fx0..=fx1 {
                if buf_400[y * W + col] != bg {
                    row_a_x0 = row_a_x0.min(col);
                    row_a_x1 = row_a_x1.max(col);
                }
            }
        }
        assert!(row_a_x0 < row_a_x1, "Doldur/Tamamı + Ortala satırı bulunamadı");
        let left_margin = row_a_x0 - fx0;
        let right_margin = (fx1 - row_a_x1).saturating_sub(6);
        assert!(
            left_margin.abs_diff(right_margin) <= 2,
            "Doldur/Tamamı + Ortala satırı ortalı değil (sol={left_margin}, sağ={right_margin})"
        );

        // Slider ortasına tıklama yakınlaştırmayı ~%250'ye getirmeli.
        let mid_x = (slider_x0 + slider_x1) as f32 / 2.0;
        let mid_y = (row_y0 + row_y1) as f32 / 2.0;
        let pos = LogicalPosition::new(mid_x, mid_y);
        win.window()
            .dispatch_event(WindowEvent::PointerMoved { position: pos });
        win.window().dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.window().dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        let mut buf_click = buf_400.clone();
        render_frame(&mut buf_click);
        let got_zoom = sg.get_picture_zoom();
        assert!(
            (230.0..=270.0).contains(&got_zoom),
            "Slider ortasına tıklama ~%250 vermeli, gelen={got_zoom}"
        );
        assert!(!zoom_cb.borrow().is_empty());

        // Alt kartın tüm durumlarında (normal, GIF gönderimi, onay, 2 satırlık hata)
        // sayfa 520 px sınırını (32 px durum satırı y=520..552) taşmamalı ve yakınlaştırma
        // satırıyla çakışmamalı.
        let check_no_overflow = |label: &str, buf: &[Rgb565Pixel]| {
            for y in 520..H {
                for x in 200..W {
                    assert_eq!(
                        buf[y * W + x],
                        bg,
                        "{label}: alt kart y={y}, x={x} noktasında durum satırına taştı"
                    );
                }
            }
            let has_gap_below_zoom = ((row_y1 + 1)..(row_y1 + 16).min(520))
                .any(|y| (fx0..=fx1).all(|x| buf[y * W + x] == bg));
            assert!(
                has_gap_below_zoom,
                "{label}: yakınlaştırma satırı (y={row_y1}) ile alt kart arasında boşluk kalmadı"
            );
        };
        check_no_overflow("normal", &buf_400);

        // GIF gönderilirken (ilerleme çubuğu satırı).
        sg.set_show_gif(true);
        sg.set_gif_chosen(true);
        sg.set_busy(true);
        sg.set_progress(0.5);
        sg.set_send_tone(4);
        sg.set_send_text("Yükleniyor… %50 · yaklaşık 15 saniye kaldı".into());
        let mut buf_state = buf_click.clone();
        render_frame(&mut buf_state);
        check_no_overflow("gif-sending", &buf_state);

        // Onay durumu (32 px "Yine de gönder" + "Vazgeç" düğmeleri).
        sg.set_show_gif(false);
        sg.set_busy(false);
        sg.set_send_tone(0);
        let confirm_msg =
            "Bu içerik zaten gönderilmişti, yazılmadı (bugün 12 yazma). Yine de gönderilsin mi?";
        sg.set_confirm_text(confirm_msg.into());
        sg.set_send_text(confirm_msg.into());
        render_frame(&mut buf_state);
        check_no_overflow("confirm", &buf_state);

        // Uzun 2 satırlık hata durumu.
        sg.set_confirm_text("".into());
        sg.set_send_tone(3);
        sg.set_send_text(
            "Gönderilemedi: stand yanıt vermedi, lütfen USB bağlantısını kontrol edip tekrar \
             deneyin (hata kodu 0x05 — iki satıra sarılan uzun hata iletisi)."
                .into(),
        );
        render_frame(&mut buf_state);
        check_no_overflow("long-error", &buf_state);
    }

    #[test]
    fn slint_locales_render_at_100_and_150_dpi_and_keep_drafts() {
        use crate::config::{Config, Profile};
        use crate::i18n::{with_locale, LanguagePref, Locale};

        init_test_platform();
        let win = AppWindow::new().unwrap();
        let pipe = format!(r"\\.\pipe\apexpanel-i18n-test-{}", std::process::id());
        let sh = Rc::new(Shell {
            win: win.as_weak(),
            bridge: bridge::Bridge::start(pipe, |_| {}),
            state: RefCell::new(EditState::new(Config {
                profiles: vec![Profile {
                    name: "Varsayılan".into(),
                    dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
                    active_stage: 2,
                    ..Profile::default()
                }],
                ..Config::default()
            })),
            loaded: Cell::new(true),
            loading: Cell::new(false),
            saving: Cell::new(false),
            save_gen: Cell::new(0),
            background_running: Cell::new(true),
            status_failed: Cell::new(false),
            active_profile: RefCell::new("Varsayılan".into()),
            pending: RefCell::new(HashMap::new()),
            next_id: Cell::new(0),
            debounce: slint::Timer::default(),
            seen: RefCell::new(None),
            inflight: RefCell::new(None),
            apply: RefCell::new(view::Apply::Applied { hour: 14, minute: 30 }),
            banner: RefCell::new((String::new(), false, false)),
            hub_error: RefCell::new(None),
            dismissed_hub: RefCell::new(None),
            last_status: RefCell::new(Some(StatusData {
                connected: true,
                mouse_awake: true,
                battery: Some(85),
                active_profile: "Varsayılan".into(),
                dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
                active_stage: 2,
                via_receiver: Some(true),
                ..StatusData::default()
            })),
            last_conn: RefCell::new(view::conn_view(&Err(ClientError::NoServer))),
            pending_spin: RefCell::new(None),
            pending_threshold: Cell::new(None),
            screen: Default::default(),
        });
        sh.install(&win);
        overview_page::install(&sh, &win);
        mouse_page::install(&sh, &win);
        keys_page::install(&sh, &win);
        profiles_page::install(&sh, &win);
        battery_page::install(&sh, &win);
        about_page::install(&sh, &win);
        win.show().unwrap();

        let synced_status = StatusData {
            connected: true,
            mouse_awake: true,
            battery: Some(85),
            active_profile: "Varsayılan".into(),
            dpi_stages: vec![0, 800, 1000, 0, 0, 0, 0, 0],
            active_stage: 2,
            via_receiver: Some(true),
            read_failed: false,
            ..StatusData::default()
        };
        sh.handle_status(Ok(synced_status.clone()));

        // Canlı dil geçişi SpinBox taslağını ve kirli (dirty) durumu bozmamalı.
        sh.set_spin_draft(
            model::SpinTarget::MouseStage {
                profile: "Varsayılan".into(),
                index: 2,
            },
            "1650",
            50,
            42000,
        );
        sh.select_language(LanguagePref::ZhCn);
        assert!(sh.pending_spin.borrow().is_some());
        assert_eq!(sh.state.borrow().cfg.language, LanguagePref::ZhCn);

        // autostart kapatılıp açıldığında autostart_silent tercihi korunmalı.
        sh.state.borrow_mut().set_autostart_silent(false);
        sh.state.borrow_mut().set_autostart(false);
        assert!(!sh.state.borrow().cfg.autostart_silent);
        sh.state.borrow_mut().set_autostart(true);
        assert!(!sh.state.borrow().cfg.autostart_silent);
        sh.state.borrow_mut().set_autostart_silent(true);

        let out_dir = std::env::var_os("APEXPANEL_RENDER_OUT").map(std::path::PathBuf::from);
        if let Some(dir) = &out_dir {
            std::fs::create_dir_all(dir).unwrap();
        }

        let mut locale_hashes = Vec::new();
        for (tag, loc) in [("en", Locale::En), ("zh_CN", Locale::ZhCn), ("tr", Locale::Tr)] {
            with_locale(loc, || {
                sh.apply_locale(loc);
                assert!(slint::select_bundled_translation(loc.slint_code()).is_ok());
                sh.handle_status(Ok(synced_status.clone()));
                sh.set_apply(view::Apply::Applied {
                    hour: 14,
                    minute: 30,
                });
                sh.refresh_all();

                let expected_def = match loc {
                    Locale::En => "Default",
                    Locale::ZhCn => "默认",
                    Locale::Tr => "Varsayılan",
                };
                {
                    use slint::Model;
                    assert_eq!(
                        win.global::<MouseState>()
                            .get_profile_names()
                            .row_data(0)
                            .unwrap()
                            .as_str(),
                        expected_def,
                        "built-in default profile must localize in UI while preserving underlying storage"
                    );
                }
                assert_eq!(sh.state.borrow().cfg.profiles[0].name, "Varsayılan");

                for (scale_tag, scale) in [("100pct", 1.0f32), ("150pct", 1.5f32)] {
                    let pw = (1046.0 * scale).round() as u32;
                    let ph = (552.0 * scale).round() as u32;
                    TEST_WIN.with(|w| {
                        if let Some(sw) = w.borrow().as_ref() {
                            sw.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                                scale_factor: scale,
                            });
                            sw.set_size(slint::PhysicalSize::new(pw, ph));
                        }
                    });
                    for (page_idx, page_name) in [
                        (0, "overview"),
                        (1, "mouse"),
                        (2, "keys"),
                        (3, "profiles"),
                        (4, "screen"),
                        (6, "application"),
                    ] {
                        win.global::<ShellState>().set_page(page_idx);
                        let img = super::test_platform::render_rgba(pw, ph);
                        assert_eq!((img.width(), img.height()), (pw, ph));
                        if page_idx == 1 && scale_tag == "100pct" {
                            locale_hashes.push(img.as_raw().clone());
                        }
                        if let Some(dir) = &out_dir {
                            img.save(dir.join(format!("{tag}_{scale_tag}_{page_name}.png")))
                                .unwrap();
                            if page_idx == 6 {
                                sh.state.borrow_mut().set_autostart_silent(false);
                                sh.refresh_all();
                                let non_silent = super::test_platform::render_rgba(pw, ph);
                                non_silent
                                    .save(dir.join(format!(
                                        "{tag}_{scale_tag}_application_nonsilent.png"
                                    )))
                                    .unwrap();
                                sh.state.borrow_mut().set_autostart(false);
                                sh.refresh_all();
                                let autostart_off = super::test_platform::render_rgba(pw, ph);
                                autostart_off
                                    .save(dir.join(format!(
                                        "{tag}_{scale_tag}_application_autostart_off.png"
                                    )))
                                    .unwrap();
                                sh.state.borrow_mut().set_autostart(true);
                                sh.state.borrow_mut().set_autostart_silent(true);
                                sh.refresh_all();
                            }
                        }
                    }

                    // Dock-only + zero-profile fixture: stand connected, mouse asleep, profiles = [].
                    if let Some(dir) = &out_dir {
                        let saved_edit = sh.state.borrow().clone();
                        *sh.state.borrow_mut() = EditState::new(Config {
                            language: saved_edit.cfg.language,
                            ..Config::default()
                        });
                        sh.handle_status(Ok(StatusData {
                            connected: true,
                            mouse_awake: false,
                            via_receiver: Some(true),
                            ..StatusData::default()
                        }));
                        sh.set_apply(view::Apply::Idle);
                        sh.refresh_all();
                        for (idx, suffix) in [
                            (1, "mouse_dock_only_empty"),
                            (4, "screen_dock_only_empty"),
                        ] {
                            win.global::<ShellState>().set_page(idx);
                            let img = super::test_platform::render_rgba(pw, ph);
                            img.save(dir.join(format!("{tag}_{scale_tag}_{suffix}.png")))
                                .unwrap();
                        }
                        *sh.state.borrow_mut() = saved_edit;
                        sh.handle_status(Ok(synced_status.clone()));
                        sh.set_apply(view::Apply::Applied {
                            hour: 14,
                            minute: 30,
                        });
                        sh.refresh_all();
                    }
                }
            });
        }
        // Üç dilin çizdiği pikseller birbirinden farklı olmalı (gerçekten çevrildi).
        assert_ne!(locale_hashes[0], locale_hashes[1], "en vs zh_CN aynı çizildi");
        assert_ne!(locale_hashes[0], locale_hashes[2], "en vs tr aynı çizildi");
        assert_ne!(locale_hashes[1], locale_hashes[2], "zh_CN vs tr aynı çizildi");

        // Varsayılan test durumunu Türkçe'ye geri al.
        crate::i18n::set_global_locale(Locale::Tr);
        let _ = slint::select_bundled_translation("tr");
        TEST_WIN.with(|w| {
            if let Some(sw) = w.borrow().as_ref() {
                sw.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                    scale_factor: 1.0,
                });
                sw.set_size(slint::PhysicalSize::new(960, 640));
            }
        });
    }

    #[test]
    fn neon_p2_2_and_p2_3_overview_thresholds_zero_dpi_preview_and_initial_read_mouse() {
        use crate::config::{Config, Profile};
        use crate::i18n::{with_locale, LanguagePref, Locale};
        use crate::ipc::{PipeResponse, StatusData};

        init_test_platform();
        let win = AppWindow::new().unwrap();
        let pipe_name = format!(r"\\.\pipe\apexpanel-neon-p23-{}", std::process::id());

        let sh = Rc::new(Shell {
            win: win.as_weak(),
            bridge: bridge::Bridge::start(pipe_name, |_| {}),
            state: RefCell::new(model::EditState::new(Config::default())),
            loaded: Cell::new(true),
            loading: Cell::new(false),
            saving: Cell::new(false),
            save_gen: Cell::new(0),
            background_running: Cell::new(true),
            status_failed: Cell::new(false),
            active_profile: RefCell::new(String::new()),
            next_id: Cell::new(1),
            pending: RefCell::new(HashMap::new()),
            debounce: slint::Timer::default(),
            seen: RefCell::new(None),
            inflight: RefCell::new(None),
            apply: RefCell::new(view::Apply::Idle),
            banner: RefCell::new((String::new(), false, false)),
            hub_error: RefCell::new(None),
            dismissed_hub: RefCell::new(None),
            last_status: RefCell::new(None),
            last_conn: RefCell::new(view::conn_view(&Err(ClientError::NoServer))),
            pending_spin: RefCell::new(None),
            pending_threshold: Cell::new(None),
            screen: Default::default(),
        });
        sh.install(&win);
        overview_page::install(&sh, &win);
        mouse_page::install(&sh, &win);
        screen_page::install(&sh, &win);

        // P2-2: Overview battery alert text reflects custom thresholds and disabled state across locales.
        sh.state.borrow_mut().cfg.battery.thresholds = vec![35, 15, 5];
        with_locale(Locale::En, || {
            sh.refresh_all();
            assert_eq!(
                win.global::<OverviewState>().get_battery_alert_text().as_str(),
                "Alerts at 35%, 15%, and 5%."
            );
        });
        sh.state.borrow_mut().set_battery_notify(false);
        with_locale(Locale::ZhCn, || {
            sh.refresh_all();
            assert_eq!(
                win.global::<OverviewState>().get_battery_alert_text().as_str(),
                "低电量提醒已关闭。"
            );
        });

        // P2-3a: Disabled 0-DPI slot in StatusData never overwrites live screen preview DPI.
        sh.handle_status(Ok(StatusData {
            connected: true,
            mouse_awake: true,
            dpi_stages: vec![0, 1600],
            active_stage: 1,
            via_receiver: Some(true),
            ..StatusData::default()
        }));
        sh.handle_status(Ok(StatusData {
            connected: true,
            mouse_awake: true,
            dpi_stages: vec![0, 1600],
            active_stage: 0,
            via_receiver: Some(true),
            ..StatusData::default()
        }));

        let deliver_mouse_reply = |sh: &Rc<Shell>| {
            let id = *sh.pending.borrow().keys().max().expect("pending ReadMouse callback");
            let cb = sh.pending.borrow_mut().remove(&id).unwrap();
            cb(
                sh,
                Ok(PipeResponse::from_data(Ok(Profile {
                    name: "Varsayılan".into(),
                    dpi_stages: vec![0, 800, 1200, 0, 0, 0, 0, 0],
                    active_stage: 2,
                    report_rate_hz: 4000,
                    ..Profile::default()
                }))),
            );
        };

        // P2-3b: Initial ReadMouse on empty profiles succeeds despite unrelated local dirty edits
        // (language/autostart) AND preserves non-mouse SpinBox draft (SwitchDelay) typed while in flight.
        *sh.state.borrow_mut() = model::EditState::new(Config::default());
        win.global::<MouseState>().invoke_read_clicked();
        sh.set_spin_draft(model::SpinTarget::SwitchDelay, "1500", 300, 10000);
        sh.state.borrow_mut().set_language(LanguagePref::En);
        sh.state.borrow_mut().set_autostart(false);
        assert!(sh.state.borrow().dirty);
        deliver_mouse_reply(&sh);
        assert_eq!(
            sh.state.borrow().cfg.profiles.len(),
            1,
            "initial ReadMouse must succeed even when unrelated local settings are dirty"
        );
        assert!(
            sh.pending_spin.borrow().is_some(),
            "initial ReadMouse must not wipe unrelated SwitchDelay SpinBox draft"
        );

        // P2-3c: If user creates a profile while initial ReadMouse was in flight, stale reply is discarded.
        *sh.state.borrow_mut() = model::EditState::new(Config::default());
        win.global::<MouseState>().invoke_read_clicked();
        sh.state.borrow_mut().create_profile("Oyun", None).unwrap();
        deliver_mouse_reply(&sh);
        assert_eq!(sh.state.borrow().cfg.profiles.len(), 1);
        assert_eq!(sh.state.borrow().cfg.profiles[0].name, "Oyun");
        assert_eq!(
            sh.state.borrow().cfg.profiles[0].report_rate_hz, 1000,
            "stale initial ReadMouse reply must not overwrite newly created Oyun profile"
        );
    }
}
