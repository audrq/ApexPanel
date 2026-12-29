//! "Ekran" sayfasının Slint ↔ `EditState` bağlantısı: önizleme (`apex_screen` ile, arka plan
//! parçasının çizdiği kodla), eklenen öğeler, gönderme ve ilerleme yoklaması.

use super::client::ClientError;
use super::model::{self, Drag, EditState};
use super::{filedlg, view, AppWindow, ScreenState, ScreenThumb, Shell, ShellState};
use crate::ipc::{PipeRequest, ScreenStatus, StatusData};
use apex_proto::screen::Rect;
use apex_screen::{Background, Design, Fit, GifQuality, Renderer, Values, WidgetKind};
use image::RgbaImage;
use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, VecModel,
};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// `app.slint` sayfa listesindeki sıra.
const PAGE: i32 = 4;
/// Öğe türleri; sıra `screen.slint`teki "ekle" düğmeleri ve `widget-kind` ile aynı. Son tür
/// (resim) eklenmez, yalnızca eski config'te bulunabilir.
const KINDS: [WidgetKind; 7] = [
    WidgetKind::BatteryPercent,
    WidgetKind::BatteryBar,
    WidgetKind::Dpi,
    WidgetKind::Profile,
    WidgetKind::Date,
    WidgetKind::Text,
    WidgetKind::Image,
];
/// Standdaki sabit resim yuvası (katman) sayısı.
const SLOTS: usize = 5;

/// Sayfanın config'e girmeyen durumu.
#[derive(Default)]
pub struct View {
    renderer: RefCell<Option<Renderer>>,
    /// Son bilinen pil/DPI/profil (fare uyurken korunur).
    live: RefCell<Values>,
    drag: Cell<Option<Drag>>,
    /// Resmin kendisi sürüklenirken basıldığı andaki kaydırma.
    image_drag: Cell<Option<(i16, i16)>>,
    /// Onay bekleyen gönderim.
    confirm: RefCell<Option<PipeRequest>>,
    gif: RefCell<Option<GifState>>,
    /// GIF çözümü sıra numarası: eski işin sonucu yeni seçime yazılmaz; arka plan
    /// çözümlemesi nesil değişince erken iptal edilir.
    gif_gen: Arc<AtomicU64>,
    /// Seçilen resmin asıl adı (config'teki yol kopyaya döner).
    picture_name: RefCell<Option<String>>,
    /// Son okunan resmin piksel boyutları (`file-info` için).
    picture_size: Cell<Option<(u32, u32)>>,
    /// `picture_size` önbelleğinin hangi dosya yoluna ait olduğu.
    picture_path: RefCell<Option<String>>,
    /// Gönderme isteği cevap bekliyor; bu sırada gelen ilerleme eskidir.
    sending: Cell<bool>,
    /// Bu pencerenin başlattığı yüklemenin başlangıcı (kalan süre için).
    send_start: Cell<Option<Instant>>,
    busy: Cell<bool>,
    progress: Cell<u8>,
    last_stand: Cell<bool>,
    polling: Cell<bool>,
    /// Hata durumundan Ok'a dönüşte taze `ScreenStatus` cevabı bekleniyor; gelene dek Gönder/Sil kapalı.
    awaiting_status: Cell<bool>,
    /// Eşitleme başladığında zaten bir yoklama uçuştaysa bitince taze yoklama tekrarlanır.
    repoll: Cell<bool>,
    ticks: Cell<u32>,
    writes_today: Cell<u32>,
    thumbs: RefCell<Vec<Option<(u64, SystemTime)>>>,
    /// Kullanıcının son tıkladığı ya da gönderdiği yuva.
    last_slot: Cell<Option<u8>>,
    /// Yuva tıklama/gönderim sonrası sabit kalır; yeni dosya seçilince yeniden önerilir.
    slot_held: Cell<bool>,
    timer: slint::Timer,
}

/// Seçili GIF'in oturumluk durumu (config'e yazılmaz): ilk kare önizleme için, kaynak içerik
/// dikdörtgeni ve akıcılık kare sayıları arka planda bir kez hesaplanır.
struct GifState {
    path: String,
    name: String,
    /// İlk karenin önbellek boyutuna küçültülmüş hali; arka plandan gelince dolur.
    first: Option<RgbaImage>,
    /// Tüm karelerin kaynak içerik dikdörtgeni (`None` = tam ekran); süre tahmini buradan.
    source_rect: Option<Rect>,
    /// Ekrandaki sıra: 0 Hızlı, 1 Dengeli, 2 Tüm kareler için kare sayıları.
    counts: Option<[usize; 3]>,
    loading: bool,
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
}

/// Resim/GIF yerleştirmesi (ekran pikseli).
#[derive(Clone, Copy)]
struct Placement {
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<ScreenState>();
    set_thumbs(&g, &[]);

    let s = sh.clone();
    g.on_shown(move || {
        draw(&s);
        poll(&s);
        sync_send(&s);
    });

    let s = sh.clone();
    g.on_canvas_pressed(move |x, y| {
        if screen_locked(&s) {
            return;
        }
        s.commit_pending_spin();
        let show_gif = s
            .win
            .upgrade()
            .is_some_and(|w| w.global::<ScreenState>().get_show_gif());
        let drag = if show_gif {
            None
        } else {
            let bounds = bounds(&s);
            s.state
                .borrow_mut()
                .screen_press(x.floor() as i32, y.floor() as i32, &bounds)
        };
        let image_drag = if drag.is_none() && can_move_image(&s) {
            active_placement(&s).map(|p| (p.offset_x, p.offset_y))
        } else {
            None
        };
        s.screen.drag.set(drag);
        s.screen.image_drag.set(image_drag);
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_canvas_dragged(move |dx, dy| {
        if screen_locked(&s) {
            return;
        }
        if let Some(drag) = s.screen.drag.get() {
            cancel_confirm_if_pending(&s);
            s.state
                .borrow_mut()
                .screen_drag(drag, dx.round() as i32, dy.round() as i32);
            redraw(&s);
            return;
        }
        let Some((ox, oy)) = s.screen.image_drag.get() else {
            return;
        };
        let Some(p) = active_placement(&s) else {
            return;
        };
        let add = |start: i16, delta: f32| {
            let v = i32::from(start) + delta.round() as i32;
            v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        };
        let next = Placement {
            offset_x: add(ox, dx),
            offset_y: add(oy, dy),
            ..p
        };
        apply_placement(&s, next);
        redraw(&s);
    });
    let s = sh.clone();
    g.on_canvas_released(move || {
        let widget = s.screen.drag.take().is_some();
        let image = s.screen.image_drag.take().is_some();
        if widget || image {
            s.refresh_all();
        }
    });
    let s = sh.clone();
    g.on_widget_delete(move || {
        if screen_locked(&s) {
            return;
        }
        s.clear_spin_if(&model::SpinTarget::ScreenWidgetSize);
        edit(&s, EditState::delete_widget);
    });
    let s = sh.clone();
    g.on_chip_clicked(move |i| {
        if screen_locked(&s) {
            return;
        }
        s.commit_pending_spin();
        let Some(&kind) = usize::try_from(i).ok().and_then(|i| KINDS[..6].get(i)) else {
            return;
        };
        let text = if kind == WidgetKind::Text {
            crate::i18n::pick("Text", "文字", "Metin").into()
        } else {
            String::new()
        };
        edit(&s, |st| st.chip_clicked(kind, text));
    });
    let s = sh.clone();
    g.on_chip_removed(move |i| {
        if screen_locked(&s) {
            return;
        }
        s.commit_pending_spin();
        let Some(&kind) = usize::try_from(i).ok().and_then(|i| KINDS[..6].get(i)) else {
            return;
        };
        edit(&s, |st| st.remove_widget_kind(kind));
    });
    let s = sh.clone();
    g.on_widget_aligned(move |i| {
        if screen_locked(&s) {
            return;
        }
        let align = match i {
            0 => view::Align::TopLeft,
            1 => view::Align::TopRight,
            2 => view::Align::BottomLeft,
            3 => view::Align::BottomRight,
            4 => view::Align::Center,
            _ => return,
        };
        let Some((w, h)) = selected_size(&s) else {
            return;
        };
        let (x, y) = view::align_pos(align, w, h);
        edit(&s, |st| st.place_widget(x, y));
    });
    let s = sh.clone();
    g.on_widget_nudged(move |dx, dy| {
        if screen_locked(&s) {
            return;
        }
        let Some((w, h)) = selected_size(&s) else {
            return;
        };
        cancel_confirm_if_pending(&s);
        s.state.borrow_mut().nudge_widget(dx, dy, w, h);
        redraw(&s);
    });
    let s = sh.clone();
    g.on_widget_resized(move |size| {
        if screen_locked(&s) {
            return;
        }
        s.clear_spin_if(&model::SpinTarget::ScreenWidgetSize);
        edit(&s, |st| {
            st.edit_widget(|w| w.size = size.clamp(8, 96) as u8)
        })
    });
    let s = sh.clone();
    g.on_widget_size_draft(move |text| {
        if screen_locked(&s) {
            return;
        }
        s.set_spin_draft(
            model::SpinTarget::ScreenWidgetSize,
            text.as_str(),
            model::WIDGET_SIZE_RANGE.0,
            model::WIDGET_SIZE_RANGE.1,
        );
    });
    let s = sh.clone();
    g.on_widget_color(move |r, g, b| {
        if screen_locked(&s) {
            return;
        }
        let color = [r, g, b].map(|c| c.clamp(0, 255) as u8);
        edit(&s, |st| st.edit_widget(|w| w.color = color));
    });
    let s = sh.clone();
    g.on_widget_text_edited(move |text| {
        if screen_locked(&s) {
            return;
        }
        cancel_confirm_if_pending(&s);
        s.state
            .borrow_mut()
            .edit_widget(|w| w.text = text.to_string());
        redraw(&s);
    });

    let s = sh.clone();
    g.on_send(move || {
        if screen_locked(&s) {
            return;
        }
        s.commit_pending_spin();
        let (design, Some(w)) = (
            s.state.borrow().design().map(|d| d.name.clone()),
            s.win.upgrade(),
        ) else {
            return;
        };
        let Some(design) = design else {
            return;
        };
        let layer = w
            .global::<ScreenState>()
            .get_slot()
            .clamp(0, SLOTS as i32 - 1) as u8;
        hold_slot(&s, layer);
        edit(&s, |st| st.move_auto(layer));
        submit(
            &s,
            PipeRequest::ScreenSend {
                design,
                layer,
                force_same: false,
                wear_ok: false,
            },
        );
    });
    let s = sh.clone();
    g.on_slot_picked(move |i| {
        let ready = s
            .win
            .upgrade()
            .is_some_and(|w| w.global::<ScreenState>().get_ready());
        let show_gif = s
            .win
            .upgrade()
            .is_some_and(|w| w.global::<ScreenState>().get_show_gif());
        if !ready || show_gif || screen_locked(&s) {
            return;
        }
        let Some(slot) = u8::try_from(i).ok().filter(|&i| usize::from(i) < SLOTS) else {
            return;
        };
        hold_slot(&s, slot);
        // Bekleyen onay ve önceki sonuç eski yuva içindi.
        cancel_confirm(&s);
        if let Some(w) = s.win.upgrade() {
            let g = w.global::<ScreenState>();
            g.set_slot(i);
            g.set_result("".into());
        }
        edit(&s, |st| st.move_auto(slot));
    });
    let s = sh.clone();
    g.on_send_confirmed(move || {
        let ready = s
            .win
            .upgrade()
            .is_some_and(|w| w.global::<ScreenState>().get_ready());
        match submit_verdict(
            ready,
            s.stand_connected(),
            s.screen.busy.get() || s.screen.awaiting_status.get(),
            s.screen.sending.get(),
        ) {
            SubmitVerdict::Allow => {
                let req = s.screen.confirm.borrow_mut().take();
                if let Some(req) = req {
                    submit(&s, req);
                }
            }
            SubmitVerdict::NoStand => {
                s.info(
                    crate::i18n::pick(
                        "Dock disconnected; connect it to upload.",
                        "底座未连接，连接后即可发送。",
                        "Stand bağlı değil; bağlanınca gönderebilirsiniz.",
                    ),
                    true,
                );
            }
            SubmitVerdict::Busy | SubmitVerdict::NotReady => {}
        }
    });
    let s = sh.clone();
    g.on_send_cancelled(move || cancel_confirm(&s));

    let s = sh.clone();
    g.on_auto_toggled(move |on| {
        if screen_locked(&s) {
            if let Some(w) = s.win.upgrade() {
                let on = s.state.borrow().cfg.screen.auto_design.is_some();
                w.global::<ScreenState>().set_auto_on(on);
            }
            return;
        }
        let Some(w) = s.win.upgrade() else {
            return;
        };
        let was_on = s.state.borrow().cfg.screen.auto_design.is_some();
        let slot = w
            .global::<ScreenState>()
            .get_slot()
            .clamp(0, SLOTS as i32 - 1) as u8;
        hold_slot(&s, slot);
        edit(&s, |st| st.set_auto(on, slot));
        if on && !was_on {
            s.info(
                crate::i18n::pick(
                    "Warning: auto-update writes to the dock's flash memory and wears it over time (up to 24 times/day). Click \"Save\" to enable.",
                    "提示：自动刷新会写入底座闪存并消耗写入寿命（每天最多 24 次），点击“保存”后生效。",
                    "Uyarı: kendiliğinden güncelleme ekranın kalıcı belleğine yazar ve ömrünü kısaltır (günde en çok 24 kez). \"Kaydet\" ile etkinleşir.",
                ),
                true,
            );
        }
    });
    let s = sh.clone();
    g.on_clock_sync_toggled(move |on| {
        if screen_locked(&s) {
            if let Some(w) = s.win.upgrade() {
                let on = s.state.borrow().cfg.screen.clock_sync;
                w.global::<ScreenState>().set_clock_sync(on);
            }
            return;
        }
        edit(&s, |st| st.edit_screen(|c| c.clock_sync = on));
    });
    let s = sh.clone();
    g.on_clock_now(move || {
        s.request(PipeRequest::ClockSync, |sh, res| {
            match Shell::ok_data(res) {
                Ok(_) => sh.info(
                    crate::i18n::pick(
                        "Dock clock synchronized.",
                        "已同步底座时间。",
                        "Standın saati eşitlendi.",
                    ),
                    false,
                ),
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not sync clock: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法同步时间：{e}"),
                        crate::i18n::Locale::Tr => format!("Saat eşitlenemedi: {e}"),
                    };
                    sh.info(msg, true);
                }
            }
        });
    });

    let s = sh.clone();
    g.on_media_pick(move || {
        if let Some(w) = s.win.upgrade() {
            let g = w.global::<ScreenState>();
            if is_screen_busy(s.screen.busy.get() || g.get_busy(), s.screen.sending.get()) {
                s.info(busy_media_message(g.get_erasing()), false);
                return;
            }
        }
        if let Some(path) = filedlg::pick_media(filedlg::active_window()) {
            choose_media(&s, path);
        }
    });
    let s = sh.clone();
    g.on_erase(move || submit(&s, PipeRequest::ScreenErase));
    // GIF'te sığdırma gönderirken okunur; resimde tasarıma yazılır.
    let s = sh.clone();
    g.on_picture_fit_selected(move |choice| {
        if screen_locked(&s) {
            return;
        }
        cancel_confirm(&s);
        let Some(p) = active_placement(&s) else {
            return;
        };
        let next = Placement {
            fit: fit_of(choice),
            ..p
        };
        apply_placement(&s, next);
        redraw(&s);
        sync_send(&s);
    });
    let s = sh.clone();
    g.on_gif_send(move || {
        if screen_locked(&s) {
            return;
        }
        let Some(w) = s.win.upgrade() else {
            return;
        };
        let Some((path, fit, zoom, offset_x, offset_y)) = ({
            let gif = s.screen.gif.borrow();
            gif.as_ref().and_then(|st| {
                st.counts
                    .filter(|_| !st.loading)
                    .map(|_| (st.path.clone(), st.fit, st.zoom, st.offset_x, st.offset_y))
            })
        }) else {
            return;
        };
        let quality = quality_of(w.global::<ScreenState>().get_gif_quality());
        submit(
            &s,
            PipeRequest::ScreenSendGif {
                path,
                fit,
                quality,
                zoom,
                offset_x,
                offset_y,
                force_same: false,
                wear_ok: false,
            },
        );
    });
    let s = sh.clone();
    g.on_picture_zoom_set(move |v| {
        if screen_locked(&s) {
            return;
        }
        let zoom = v.round().clamp(100.0, 400.0) as u16;
        zoom_to(&s, zoom);
    });
    let s = sh.clone();
    g.on_picture_zoom_released(move |_v| {
        if is_gif(&s) {
            sync_send(&s);
        }
    });
    let s = sh.clone();
    g.on_picture_zoomed(move |dir| {
        if !screen_locked(&s) {
            zoom_step(&s, dir);
        }
    });
    let s = sh.clone();
    g.on_picture_centered(move || {
        if !screen_locked(&s) {
            center_image(&s);
        }
    });
    let s = sh.clone();
    g.on_picture_nudged(move |dx, dy| {
        if !screen_locked(&s) {
            move_image_by(&s, dx, dy);
        }
    });
    let s = sh.clone();
    g.on_gif_quality_selected(move |i| {
        if screen_locked(&s) {
            return;
        }
        cancel_confirm(&s);
        if let Some(w) = s.win.upgrade() {
            w.global::<ScreenState>().set_gif_quality(i.clamp(0, 2));
        }
        sync_send(&s);
    });

    let s = sh.clone();
    win.window().on_winit_window_event(move |_, event| {
        if let WindowEvent::DroppedFile(path) = event {
            drop_file(&s, path);
        }
        EventResult::Propagate
    });

    let s = sh.clone();
    sh.screen.timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(500),
        move || {
            let ticks = s.screen.ticks.get().wrapping_add(1);
            s.screen.ticks.set(ticks);
            // Stand bağlantı durumu arka plan kapanınca da eşitlensin.
            if let Some(w) = s.win.upgrade() {
                if w.global::<ShellState>().get_stand() != s.screen.last_stand.get() {
                    sync_send(&s);
                }
            }
            // Yükleme sürerken ya da eşitleme beklerken her vuruşta, boşta 3 saniyede bir.
            if s.screen.busy.get() || s.screen.awaiting_status.get() || ticks.is_multiple_of(6) {
                poll(&s);
            }
        },
    );
}

/// Durumu arayüze yazar; `ready` config henüz alınmadıysa denetimleri kapatır.
pub fn refresh(sh: &Shell, win: &AppWindow, st: &EditState, ready: bool) {
    let g = win.global::<ScreenState>();
    let cfg = &st.cfg.screen;
    g.set_ready(ready);

    let on: Vec<bool> = KINDS.iter().map(|&k| st.has_widget(k)).collect();
    g.set_widget_on(ModelRc::new(VecModel::from(on)));

    let widget = st.widget();
    let selected_kind = widget.map(|(_, w)| w.kind);
    let sel: Vec<bool> = KINDS[..6]
        .iter()
        .map(|&k| selected_kind == Some(k))
        .collect();
    g.set_widget_selected(ModelRc::new(VecModel::from(sel)));
    g.set_widget_index(widget.map_or(-1, |(i, _)| i as i32));
    if let Some((_, w)) = widget {
        g.set_widget_kind(KINDS.iter().position(|&k| k == w.kind).unwrap_or(0) as i32);
        g.set_widget_size(w.size.clamp(8, 96).into());
        g.set_widget_text(w.text.as_str().into());
    }

    g.set_auto_on(cfg.auto_design.is_some());
    g.set_clock_sync(cfg.clock_sync);
    let picture = st.design();
    let image = picture.and_then(|d| d.background.image.as_deref());
    g.set_has_picture(image.is_some() || picture.is_some_and(|d| !d.widgets.is_empty()));
    let name = if g.get_show_gif() {
        sh.screen.gif.borrow().as_ref().map(|s| s.name.clone())
    } else {
        image.map(|p| picture_label(sh.screen.picture_name.borrow().as_deref(), p))
    };
    g.set_picture_name(name.unwrap_or_default().into());
    match image {
        Some(p) => {
            if sh.screen.picture_path.borrow().as_deref() != Some(p) {
                let dims = apex_screen::image_dimensions(Path::new(p)).ok();
                sh.screen.picture_size.set(dims);
                *sh.screen.picture_path.borrow_mut() = Some(p.to_string());
            }
        }
        None => {
            sh.screen.picture_size.set(None);
            *sh.screen.picture_path.borrow_mut() = None;
        }
    }
    if g.get_show_gif() {
        let gif = sh.screen.gif.borrow();
        if let Some(s) = gif.as_ref() {
            g.set_picture_fit(choice_of(s.fit));
            g.set_picture_zoom(f32::from(s.zoom));
        }
    } else if let Some(d) = picture.filter(|d| d.background.image.is_some()) {
        g.set_picture_fit(choice_of(d.background.fit));
        g.set_picture_zoom(f32::from(d.background.zoom));
    } else {
        g.set_picture_zoom(100.0);
    }

    let auto_slot = cfg.auto_design.as_ref().map(|_| cfg.auto_layer);
    g.set_auto_slot(auto_slot.map_or(-1, i32::from));
    suggest_slot(sh, &g, false);

    draw_with(sh, win, st);
    sync_send(sh);
}

/// Sabitlenmemiş yuva seçimini yeniler. Kendiliğinden güncelleme açıkken eldeki resmin yuvası
/// onunkidir; yeni dosyada dolu olan o yuva atlanır.
fn suggest_slot(sh: &Shell, g: &ScreenState<'_>, new_file: bool) {
    if sh.screen.slot_held.get() {
        return;
    }
    let thumbs = sh.screen.thumbs.borrow();
    let filled: [bool; SLOTS] = std::array::from_fn(|i| thumbs.get(i).is_some_and(Option::is_some));
    let auto = u8::try_from(g.get_auto_slot()).ok();
    let slot = match auto {
        Some(a) if !new_file => a,
        _ => {
            let taken = auto.filter(|&a| filled.get(usize::from(a)) == Some(&true));
            default_slot(filled, taken, sh.screen.last_slot.get())
        }
    };
    g.set_slot(slot.into());
}

/// İlk boş yuva; hepsi doluysa son seçilen, o da yoksa ilki. Otomatik panonunki atlanır.
fn default_slot(filled: [bool; SLOTS], auto: Option<u8>, last: Option<u8>) -> u8 {
    let free = |i: &u8| Some(*i) != auto;
    (0..SLOTS as u8)
        .filter(free)
        .find(|&i| !filled[usize::from(i)])
        .or_else(|| last.filter(free))
        .or_else(|| (0..SLOTS as u8).find(free))
        .unwrap_or(0)
}

fn hold_slot(sh: &Shell, slot: u8) {
    sh.screen.last_slot.set(Some(slot));
    sh.screen.slot_held.set(true);
}

/// Config yerine geçince geçersiz kalan durumlar.
pub fn reset_transient(sh: &Shell, win: &AppWindow) {
    sh.screen.drag.set(None);
    sh.screen.image_drag.set(None);
    sh.screen.confirm.borrow_mut().take();
    let g = win.global::<ScreenState>();
    g.set_confirm_text("".into());
    g.set_overlay(0);
    sync_send(sh);
}

/// Arka planın durum cevabından canlı değerleri alır; bilinmeyen değer eskisini silmez.
/// Hata durumundan `Ok`'a dönüldüyse ekran durumunu hemen yeniden yoklar.
pub fn on_status(sh: &Rc<Shell>, st: &StatusData, recovered: bool) {
    let changed = {
        let mut live = sh.screen.live.borrow_mut();
        let old = live.clone();
        live.battery = st.battery.or(live.battery);
        live.dpi = st
            .dpi_stages
            .get(usize::from(st.active_stage))
            .copied()
            .filter(|&v| v != 0)
            .or(live.dpi);
        if !st.active_profile.is_empty() {
            live.profile.clone_from(&st.active_profile);
        }
        let now = crate::screen_store::local_now().0;
        live.date = (now.year, now.month, now.day);
        *live != old
    };
    if changed {
        draw(sh);
    }
    sync_send(sh);
    if recovered || sh.screen.awaiting_status.get() {
        poll(sh);
    }
}

/// Hata durumundan `Ok`'a dönüşte taze `ScreenStatus` gelene dek Gönder/Sil kilitlenir.
pub fn begin_status_sync(sh: &Shell) {
    sh.screen.awaiting_status.set(true);
    if sh.screen.polling.get() {
        sh.screen.repoll.set(true);
    }
}

pub fn awaiting_status(sh: &Shell) -> bool {
    sh.screen.awaiting_status.get()
}

fn finish_status_sync(sh: &Shell, win: &AppWindow) {
    if sh.screen.awaiting_status.replace(false) {
        win.global::<ShellState>().set_stand(sh.stand_connected());
    }
}

fn edit(sh: &Shell, f: impl FnOnce(&mut EditState)) {
    cancel_confirm_if_pending(sh);
    f(&mut sh.state.borrow_mut());
    sh.refresh_all();
}

/// Sürükleme ve kaydırıcı sırasında: yalnızca tuval ve "kaydedilmedi" durumu.
fn redraw(sh: &Shell) {
    sh.sync_screen_dirty();
    draw(sh);
}

fn draw(sh: &Shell) {
    if let Some(win) = sh.win.upgrade() {
        draw_with(sh, &win, &sh.state.borrow());
    }
}

/// Tuvali ve seçim çerçevesini çizer (sayfa görünmüyorsa atlanır: yazı tipi yüklenmesin).
fn draw_with(sh: &Shell, win: &AppWindow, st: &EditState) {
    if win.global::<ShellState>().get_page() != PAGE {
        return;
    }
    let g = win.global::<ScreenState>();
    if g.get_show_gif() {
        draw_gif_preview(sh);
        g.set_has_selection(false);
        return;
    }
    let mut slot = sh.screen.renderer.borrow_mut();
    if slot.is_none() {
        match Renderer::new() {
            Ok(r) => *slot = Some(r),
            Err(e) => {
                g.set_picture_warning(e.into());
                return;
            }
        }
    }
    let Some(renderer) = slot.as_mut() else {
        return;
    };
    let Some(design) = st.design() else {
        g.set_picture(Image::default());
        g.set_picture_warning("".into());
        g.set_has_selection(false);
        return;
    };
    let values = sh.screen.live.borrow();
    let (picture, warning) = render(renderer, design, &values);
    g.set_picture(picture);
    g.set_picture_warning(warning.into());
    g.set_has_selection(st.widget().is_some());
    if let Some((_, w)) = st.widget() {
        let (x, y, width, height) = renderer.bounds(w, &values);
        g.set_sel_x(x.into());
        g.set_sel_y(y.into());
        g.set_sel_w(width.max(8).into());
        g.set_sel_h(height.into());
    }
}

/// Tasarımın görüntüsü ve çizim uyarıları.
fn render(renderer: &mut Renderer, design: &Design, values: &Values) -> (Image, String) {
    let out = renderer.render(design, values);
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&out.rgb, 128, 128);
    (Image::from_rgb8(buffer), out.warnings.join("\n"))
}

/// GIF önizlemesi: ilk karenin bellekteki kopyası, cihaza gidecek kareyle aynı
/// `render_placed` formülüyle 128×128 çizilir. İlk kare gelmeden varsayılan görünür.
fn draw_gif_preview(sh: &Shell) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    let gif = sh.screen.gif.borrow();
    let Some(state) = gif.as_ref() else {
        g.set_gif_preview(Image::default());
        return;
    };
    let Some(first) = state.first.as_ref() else {
        g.set_gif_preview(Image::default());
        return;
    };
    let rgb = apex_screen::render_placed(
        first,
        [0, 0, 0],
        state.fit,
        state.zoom,
        state.offset_x,
        state.offset_y,
    );
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&rgb, 128, 128);
    g.set_gif_preview(Image::from_rgb8(buffer));
}

/// Ekrandaki akıcılık sırası: 0 Hızlı, 1 Dengeli, 2 Tüm kareler.
fn quality_of(choice: i32) -> GifQuality {
    match choice {
        0 => GifQuality::Fast,
        1 => GifQuality::Balanced,
        _ => GifQuality::Full,
    }
}

fn quality_index(quality: GifQuality) -> i32 {
    match quality {
        GifQuality::Fast => 0,
        GifQuality::Balanced => 1,
        GifQuality::Full => 2,
    }
}

/// Yeni GIF için varsayılan akıcılık: 60'tan çok kare varsa Dengeli, değilse tüm kareler.
fn default_gif_quality(source_frames: usize) -> GifQuality {
    if source_frames > 60 {
        GifQuality::Balanced
    } else {
        GifQuality::Full
    }
}

/// GIF seçildiği anda (hesap bitmeden) gösterilecek varsayılan akıcılık: kare sayısını
/// pikselleri çözmeden okur, analiz bitince geçerli olacak seçimle eşleşir.
fn initial_gif_quality(path: &Path) -> GifQuality {
    const MAX_BYTES: u64 = 20 * 1024 * 1024;
    let ok = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES);
    if !ok {
        return GifQuality::Balanced;
    }
    match std::fs::read(path)
        .ok()
        .and_then(|data| apex_screen::count_gif_frames(&data).ok())
    {
        Some(frames) => default_gif_quality(frames),
        None => GifQuality::Balanced,
    }
}

/// GIF süre tahminleri: kaynak içerik dikdörtgeni yerleştirmeye yansıtılır, kareler
/// çözülmez; ekrandaki sıra `[Hızlı, Dengeli, Tüm kareler]`.
fn gif_estimate_ms(
    source_rect: Option<Rect>,
    src_size: (u32, u32),
    fit: Fit,
    zoom: u16,
    offset_x: i16,
    offset_y: i16,
    counts: [usize; 3],
) -> [u64; 3] {
    let rect = match source_rect {
        Some(rect) => apex_screen::project_source_rect(
            rect,
            src_size.0,
            src_size.1,
            fit,
            zoom,
            offset_x,
            offset_y,
        )
        .unwrap_or(Rect::FULL),
        None => Rect::FULL,
    };
    counts.map(|count| apex_screen::duration_ms_for(count, rect))
}

fn gif_estimate_for(state: &GifState, counts: [usize; 3]) -> [u64; 3] {
    let size = state
        .first
        .as_ref()
        .map(|img| (img.width(), img.height()))
        .unwrap_or((0, 0));
    gif_estimate_ms(
        state.source_rect,
        size,
        state.fit,
        state.zoom,
        state.offset_x,
        state.offset_y,
        counts,
    )
}

fn is_gif(sh: &Shell) -> bool {
    sh.win
        .upgrade()
        .is_some_and(|w| w.global::<ScreenState>().get_show_gif())
}

/// Aktif görüntünün (sabit resim ya da GIF) yerleştirmesi.
fn active_placement(sh: &Shell) -> Option<Placement> {
    let win = sh.win.upgrade()?;
    let g = win.global::<ScreenState>();
    if g.get_show_gif() {
        let gif = sh.screen.gif.borrow();
        let s = gif.as_ref()?;
        Some(Placement {
            fit: s.fit,
            zoom: s.zoom,
            offset_x: s.offset_x,
            offset_y: s.offset_y,
        })
    } else {
        let st = sh.state.borrow();
        let bg = &st.design()?.background;
        Some(Placement {
            fit: bg.fit,
            zoom: bg.zoom,
            offset_x: bg.offset_x,
            offset_y: bg.offset_y,
        })
    }
}

fn can_move_image(sh: &Shell) -> bool {
    let Some(win) = sh.win.upgrade() else {
        return false;
    };
    if win.global::<ScreenState>().get_show_gif() {
        sh.screen
            .gif
            .borrow()
            .as_ref()
            .is_some_and(|s| s.first.is_some())
    } else {
        sh.state
            .borrow()
            .design()
            .is_some_and(|d| d.background.image.is_some())
    }
}

/// Sabit resmin kaynak boyutları (çizicideki önbellek boyutuyla aynı).
fn static_image_dims(sh: &Shell) -> Option<(u32, u32)> {
    let has_image = sh
        .state
        .borrow()
        .design()
        .is_some_and(|d| d.background.image.is_some());
    if !has_image {
        return None;
    }
    sh.screen
        .picture_size
        .get()
        .map(|(w, h)| apex_screen::cached_dimensions(w, h))
}

fn clamp_placement(p: Placement, dims: Option<(u32, u32)>) -> Placement {
    let zoom = apex_screen::clamp_zoom(p.zoom);
    let (offset_x, offset_y) = match dims {
        Some((w, h)) if w > 0 && h > 0 => {
            apex_screen::clamp_offset(w, h, p.fit, zoom, p.offset_x, p.offset_y)
        }
        _ => (p.offset_x, p.offset_y),
    };
    Placement {
        zoom,
        offset_x,
        offset_y,
        ..p
    }
}

fn set_placement_ui(g: &ScreenState<'_>, p: Placement) {
    g.set_picture_fit(choice_of(p.fit));
    let zoom = f32::from(p.zoom);
    if (g.get_picture_zoom() - zoom).abs() > 0.01 {
        g.set_picture_zoom(zoom);
    }
}

/// Yerleştirmeyi uygular: sabit resimde tasarıma yazar, GIF'te oturumda tutar.
/// Zoom ya da fit değişince kaydırma sınırlara yeniden çekilir.
fn apply_placement(sh: &Shell, p: Placement) -> bool {
    let Some(win) = sh.win.upgrade() else {
        return false;
    };
    let g = win.global::<ScreenState>();
    if g.get_show_gif() {
        let dims = {
            let gif = sh.screen.gif.borrow();
            gif.as_ref()
                .and_then(|s| s.first.as_ref())
                .map(|img| (img.width(), img.height()))
        };
        let p = clamp_placement(p, dims);
        let changed = {
            let mut held = sh.screen.gif.borrow_mut();
            let Some(s) = held.as_mut() else {
                return false;
            };
            let changed = s.fit != p.fit
                || s.zoom != p.zoom
                || s.offset_x != p.offset_x
                || s.offset_y != p.offset_y;
            if changed {
                s.fit = p.fit;
                s.zoom = p.zoom;
                s.offset_x = p.offset_x;
                s.offset_y = p.offset_y;
            }
            changed
        };
        set_placement_ui(&g, p);
        if changed {
            cancel_confirm_if_pending(sh);
        }
        changed
    } else {
        let dims = static_image_dims(sh);
        let p = clamp_placement(p, dims);
        let mut changed = false;
        {
            let mut st = sh.state.borrow_mut();
            st.edit_design(|d| {
                let bg = &mut d.background;
                changed = (bg.fit, bg.zoom, bg.offset_x, bg.offset_y)
                    != (p.fit, p.zoom, p.offset_x, p.offset_y);
                if changed {
                    bg.fit = p.fit;
                    bg.zoom = p.zoom;
                    bg.offset_x = p.offset_x;
                    bg.offset_y = p.offset_y;
                }
            });
        }
        set_placement_ui(&g, p);
        if changed {
            cancel_confirm_if_pending(sh);
        }
        changed
    }
}

/// Kullanıcı yakınlaştırması (slider); %100–%400 aralığında kırpılır.
fn zoom_to(sh: &Shell, zoom: u16) {
    let Some(p) = active_placement(sh) else {
        return;
    };
    let next = Placement {
        zoom: zoom.clamp(100, 400),
        ..p
    };
    cancel_confirm_if_pending(sh);
    apply_placement(sh, next);
    redraw(sh);
}

fn zoom_step(sh: &Shell, dir: i32) {
    let Some(p) = active_placement(sh) else {
        return;
    };
    let current = i32::from(p.zoom.clamp(100, 400));
    let next = (current + dir.signum() * 10).clamp(100, 400) as u16;
    zoom_to(sh, next);
    if is_gif(sh) {
        sync_send(sh);
    }
}

fn center_image(sh: &Shell) {
    let Some(p) = active_placement(sh) else {
        return;
    };
    let next = Placement {
        offset_x: 0,
        offset_y: 0,
        ..p
    };
    cancel_confirm_if_pending(sh);
    apply_placement(sh, next);
    redraw(sh);
    if is_gif(sh) {
        sync_send(sh);
    }
}

fn move_image_by(sh: &Shell, dx: i32, dy: i32) {
    if !can_move_image(sh) {
        return;
    }
    let Some(p) = active_placement(sh) else {
        return;
    };
    let add = |start: i16, delta: i32| {
        (i32::from(start) + delta).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    };
    let next = Placement {
        offset_x: add(p.offset_x, dx),
        offset_y: add(p.offset_y, dy),
        ..p
    };
    cancel_confirm_if_pending(sh);
    if apply_placement(sh, next) {
        redraw(sh);
        if is_gif(sh) {
            sync_send(sh);
        }
    }
}

/// Resim görünümünün sığdırma seçimi: 0 "Ekranı doldur", 1 "Tamamı görünsün".
fn fit_of(choice: i32) -> Fit {
    if choice == 1 {
        Fit::Contain
    } else {
        Fit::Cover
    }
}

fn choice_of(fit: Fit) -> i32 {
    i32::from(fit == Fit::Contain)
}

fn picture_label(chosen: Option<&str>, path: &str) -> String {
    match chosen {
        Some(name) => name.to_string(),
        None => Some(file_name(path))
            .filter(|n| !n.starts_with("img-"))
            .unwrap_or_else(|| {
                crate::i18n::pick("Saved image", "已保存图片", "Kayıtlı resim").into()
            }),
    }
}

/// Arka plana yeni resim: yakınlık ve konum sıfırlanır.
fn set_image(bg: &mut Background, path: String) {
    bg.image = Some(path);
    bg.zoom = 100;
    bg.offset_x = 0;
    bg.offset_y = 0;
}

/// Seçili tasarımın parçacık alanları.
fn bounds(sh: &Shell) -> Vec<(i16, i16, u16, u16)> {
    let st = sh.state.borrow();
    let values = sh.screen.live.borrow();
    let mut slot = sh.screen.renderer.borrow_mut();
    match (slot.as_mut(), st.design()) {
        (Some(r), Some(d)) => d.widgets.iter().map(|w| r.bounds(w, &values)).collect(),
        _ => Vec::new(),
    }
}

/// Seçili parçacığın piksel boyutları (genişlik, yükseklik).
fn selected_size(sh: &Shell) -> Option<(u16, u16)> {
    let st = sh.state.borrow();
    let (_, widget) = st.widget()?;
    let values = sh.screen.live.borrow();
    let mut slot = sh.screen.renderer.borrow_mut();
    if slot.is_none() {
        *slot = Renderer::new().ok();
    }
    let (_, _, w, h) = slot.as_mut()?.bounds(widget, &values);
    Some((w, h))
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn check_image(sh: &Shell, path: &str) -> bool {
    // Aynı yoldaki dosya değişmiş olabilir.
    if let Some(r) = sh.screen.renderer.borrow_mut().as_mut() {
        r.clear_cache();
    }
    match apex_screen::load_image(Path::new(path)) {
        Ok(img) => {
            sh.screen.picture_size.set(Some((img.width(), img.height())));
            *sh.screen.picture_path.borrow_mut() = Some(path.to_string());
            true
        }
        Err(e) => {
            sh.info(e, true);
            false
        }
    }
}

fn choose_gif(sh: &Shell, path: String) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    let gen = sh
        .screen
        .gif_gen
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    let name = file_name(&path);
    let fit = fit_of(g.get_picture_fit());
    let state = GifState {
        path: path.clone(),
        name: name.clone(),
        first: None,
        source_rect: None,
        counts: None,
        loading: true,
        fit,
        zoom: 100,
        offset_x: 0,
        offset_y: 0,
    };
    *sh.screen.gif.borrow_mut() = Some(state);
    // Kare sayısı çözülmeden okunur; hesap bitince geçerli olacak varsayılan baştan görünür.
    g.set_gif_quality(quality_index(initial_gif_quality(Path::new(&path))));
    g.set_picture_fit(choice_of(fit));
    g.set_picture_zoom(100.0);
    g.set_has_selection(false);
    g.set_picture_name(name.into());
    g.set_gif_chosen(true);
    g.set_show_gif(true);
    g.set_gif_preview(Image::default());
    sync_send(sh);
    if let Err(e) = spawn_gif_analysis(gen, path, Arc::clone(&sh.screen.gif_gen)) {
        let msg = match crate::i18n::locale() {
            crate::i18n::Locale::En => format!("Could not open GIF: {e}"),
            crate::i18n::Locale::ZhCn => format!("无法打开 GIF：{e}"),
            crate::i18n::Locale::Tr => format!("GIF açılamadı: {e}"),
        };
        reject_gif_selection(sh, msg);
    }
}

/// Arka plan GIF çözümü olayları; `gen` eski seçimlerin sonucunu ayıklar.
enum GifEvent {
    First {
        gen: u64,
        path: String,
        image: RgbaImage,
    },
    Done {
        gen: u64,
        path: String,
        result: Result<apex_screen::GifAnalysis, String>,
    },
}

fn spawn_gif_analysis(
    gen: u64,
    path: String,
    gen_counter: Arc<AtomicU64>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("apexpanel-gif".into())
        .spawn(move || {
            let first_path = path.clone();
            let result = apex_screen::analyze_gif(
                Path::new(&path),
                |first| {
                    let image = first.clone();
                    let path = first_path.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        apply_gif_event(GifEvent::First { gen, path, image });
                    });
                },
                || gen_counter.load(Ordering::SeqCst) != gen,
            );
            let _ = slint::invoke_from_event_loop(move || {
                apply_gif_event(GifEvent::Done { gen, path, result });
            });
        })
        .map(|_| ())
}

/// GIF çözümü olayı hâlâ güncel seçime ait mi (sıra numarası ve yol).
fn gif_event_matches(current_gen: u64, gen: u64, current_path: Option<&str>, path: &str) -> bool {
    current_gen == gen && current_path == Some(path)
}

/// GIF bitince seçimin ne olacağı: tek kareli GIF sabit resme geçer, gönderim/silme sürerken
/// seçim değiştirilmez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GifDoneAction {
    Apply,
    SwitchToStatic,
    RejectLocked,
}

fn gif_done_action(source_frames: usize, locked: bool) -> GifDoneAction {
    if source_frames >= 2 {
        GifDoneAction::Apply
    } else if locked {
        GifDoneAction::RejectLocked
    } else {
        GifDoneAction::SwitchToStatic
    }
}

/// Seçili GIF durumunu temizler; bekleyen çözümleme sonuçları geçersiz olur.
fn clear_gif_selection(sh: &Shell) {
    sh.screen.gif_gen.fetch_add(1, Ordering::SeqCst);
    *sh.screen.gif.borrow_mut() = None;
    if let Some(win) = sh.win.upgrade() {
        let g = win.global::<ScreenState>();
        g.set_gif_chosen(false);
        g.set_show_gif(false);
        g.set_gif_preview(Image::default());
        g.set_gif_info("".into());
    }
}

/// GIF çözülemedi ya da uygulanamadı: seçimi temizle, Türkçe hatayı göster, arayüzü eşitle.
fn reject_gif_selection(sh: &Shell, message: String) {
    clear_gif_selection(sh);
    sh.info(message, true);
    sh.refresh_all();
}

fn apply_gif_event(event: GifEvent) {
    let Some(sh) = super::SHELL.with(|s| s.borrow().clone()) else {
        return;
    };
    match event {
        GifEvent::First { gen, path, image } => {
            let current_path = sh.screen.gif.borrow().as_ref().map(|s| s.path.clone());
            if !gif_event_matches(
                sh.screen.gif_gen.load(Ordering::SeqCst),
                gen,
                current_path.as_deref(),
                &path,
            ) {
                return;
            }
            let mut gif = sh.screen.gif.borrow_mut();
            let Some(state) = gif.as_mut() else {
                return;
            };
            state.first = Some(image);
            drop(gif);
            draw_gif_preview(&sh);
        }
        GifEvent::Done { gen, path, result } => {
            let current_path = sh.screen.gif.borrow().as_ref().map(|s| s.path.clone());
            if !gif_event_matches(
                sh.screen.gif_gen.load(Ordering::SeqCst),
                gen,
                current_path.as_deref(),
                &path,
            ) {
                return;
            }
            let Some(win) = sh.win.upgrade() else {
                return;
            };
            match result {
                Ok(analysis) => match gif_done_action(analysis.source_frames, screen_locked(&sh)) {
                    GifDoneAction::RejectLocked => {
                        reject_gif_selection(
                            &sh,
                            crate::i18n::pick(
                                "Could not change GIF: upload or erase is in progress.",
                                "无法更换 GIF：当前正在上传或清空闪存。",
                                "GIF değiştirilemedi: gönderim ya da silme sürüyor.",
                            )
                            .into(),
                        );
                    }
                    GifDoneAction::SwitchToStatic => {
                        // Tek karelik GIF sabit resim akışına yönlendirilir.
                        if let Some(s) = sh.screen.gif.borrow_mut().as_mut() {
                            s.loading = false;
                        }
                        choose_static_image(&sh, path);
                    }
                    GifDoneAction::Apply => {
                        let quality = default_gif_quality(analysis.source_frames);
                        {
                            let mut gif = sh.screen.gif.borrow_mut();
                            let Some(s) = gif.as_mut() else {
                                return;
                            };
                            if s.first.is_none() {
                                s.first = Some(analysis.first);
                            }
                            s.source_rect = analysis.source_rect;
                            s.counts = Some(analysis.counts);
                            s.loading = false;
                        }
                        win.global::<ScreenState>()
                            .set_gif_quality(quality_index(quality));
                        draw_gif_preview(&sh);
                        sync_send(&sh);
                    }
                },
                Err(e) => {
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Could not open GIF: {e}"),
                        crate::i18n::Locale::ZhCn => format!("无法打开 GIF：{e}"),
                        crate::i18n::Locale::Tr => format!("GIF açılamadı: {e}"),
                    };
                    reject_gif_selection(&sh, msg);
                }
            }
        }
    }
}

/// Sabit resim akışı: arka plan tasarımına resmi koyar (tek karelik GIF de buraya gelir).
/// Başarısızsa `false`; GIF seçimi varsa temizlenip arayüz eşitlenir.
fn choose_static_image(sh: &Shell, path: String) -> bool {
    let Some(win) = sh.win.upgrade() else {
        return false;
    };
    if !check_image(sh, &path) {
        if sh.screen.gif.borrow().is_some() || win.global::<ScreenState>().get_show_gif() {
            clear_gif_selection(sh);
        }
        sh.refresh_all();
        return false;
    }
    // Bekleyen GIF çözümü varsa sonucu artık geçersiz.
    clear_gif_selection(sh);
    let g = win.global::<ScreenState>();
    let fit = fit_of(g.get_picture_fit());
    // Yuva bu dosya için sabitlenir; kendiliğinden güncelleme de oraya geçer.
    let slot = g.get_slot().clamp(0, SLOTS as i32 - 1) as u8;
    sh.screen.slot_held.set(true);
    *sh.screen.picture_name.borrow_mut() = Some(file_name(&path));
    edit(sh, |st| {
        let i = st.picture_design();
        st.edit_screen(|c| {
            let bg = &mut c.designs[i].background;
            set_image(bg, path);
            bg.fit = fit;
        });
        st.move_auto(slot);
    });
    true
}

/// Gönderim ya da silme sürerken dosya değiştirmeyi engelleyen kararlar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaDrop {
    Ignore,
    Busy,
    Unsupported,
    Accept,
}

fn is_screen_busy(busy: bool, sending: bool) -> bool {
    busy || sending
}

fn busy_media_message(erasing: bool) -> &'static str {
    if erasing {
        crate::i18n::pick(
            "Cannot change image while erasing dock memory.",
            "正在清空底座闪存，暂不可更换图片。",
            "Silme işlemi sürerken resim değiştirilemez.",
        )
    } else {
        crate::i18n::pick(
            "Cannot change image while upload is in progress.",
            "正在上传到底座，暂不可更换图片。",
            "Gönderim sürerken resim değiştirilemez.",
        )
    }
}

fn media_drop_decision(on_page: bool, ready: bool, busy: bool, supported: bool) -> MediaDrop {
    if !on_page || !ready {
        MediaDrop::Ignore
    } else if busy {
        MediaDrop::Busy
    } else if !supported {
        MediaDrop::Unsupported
    } else {
        MediaDrop::Accept
    }
}

/// Standa gönderim ya da silme isteğinden önce bağlantı ve meşguliyet denetimi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmitVerdict {
    Allow,
    NotReady,
    NoStand,
    Busy,
}

fn submit_verdict(ready: bool, stand: bool, busy: bool, sending: bool) -> SubmitVerdict {
    if !ready {
        SubmitVerdict::NotReady
    } else if is_screen_busy(busy, sending) {
        SubmitVerdict::Busy
    } else if !stand {
        SubmitVerdict::NoStand
    } else {
        SubmitVerdict::Allow
    }
}

/// GIF ise GIF gönderimine, resimse "Resim" tasarımının arka planına (eklenen öğeler kalır).
fn choose_media(sh: &Shell, path: String) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    if is_screen_busy(sh.screen.busy.get() || g.get_busy(), sh.screen.sending.get()) {
        sh.info(busy_media_message(g.get_erasing()), false);
        return;
    }
    cancel_confirm(sh);
    g.set_result("".into());
    // Yeni dosya: yuva yeniden önerilir.
    sh.screen.slot_held.set(false);
    suggest_slot(sh, &g, true);
    let gif = Path::new(&path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    if gif {
        choose_gif(sh, path);
    } else {
        choose_static_image(sh, path);
    }
}

/// Pencereye bırakılan dosya, seçilen dosya sayılır.
fn drop_file(sh: &Shell, path: &Path) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let on_page = win.global::<ShellState>().get_page() == PAGE;
    let g = win.global::<ScreenState>();
    let busy = is_screen_busy(sh.screen.busy.get() || g.get_busy(), sh.screen.sending.get());
    let supported = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["png", "jpg", "jpeg", "gif"]
            .iter()
            .any(|s| e.eq_ignore_ascii_case(s))
    });
    match media_drop_decision(on_page, g.get_ready(), busy, supported) {
        MediaDrop::Ignore => {}
        MediaDrop::Busy => sh.info(busy_media_message(g.get_erasing()), false),
        MediaDrop::Unsupported => {
            sh.info(
                crate::i18n::pick(
                    "Only PNG, JPG, and GIF files are supported.",
                    "仅支持 PNG、JPG 与 GIF 格式文件。",
                    "Yalnızca png, jpg ve gif dosyaları kullanılabilir.",
                ),
                true,
            );
        }
        MediaDrop::Accept => choose_media(sh, path.to_string_lossy().into_owned()),
    }
}

/// "Aynı içerik, yine de gönder" onayı; günlük yazma onayının yerine geçmez.
fn force_same(mut req: PipeRequest) -> PipeRequest {
    if let PipeRequest::ScreenSend { force_same, .. }
    | PipeRequest::ScreenSendGif { force_same, .. } = &mut req
    {
        *force_same = true;
    }
    req
}

/// Günlük 50+ yazma onayı.
fn wear_ok(mut req: PipeRequest) -> PipeRequest {
    if let PipeRequest::ScreenSend { wear_ok, .. } | PipeRequest::ScreenSendGif { wear_ok, .. } =
        &mut req
    {
        *wear_ok = true;
    }
    req
}

fn set_result(sh: &Shell, text: &str, error: bool) {
    if let Some(w) = sh.win.upgrade() {
        let g = w.global::<ScreenState>();
        g.set_result_error(error);
        g.set_result(text.into());
    }
    sync_send(sh);
}

fn set_confirm(sh: &Shell, text: &str) {
    if let Some(w) = sh.win.upgrade() {
        w.global::<ScreenState>().set_confirm_text(text.into());
    }
    sync_send(sh);
}

fn cancel_confirm(sh: &Shell) {
    sh.screen.confirm.borrow_mut().take();
    set_confirm(sh, "");
}

/// Bekleyen "Yine de gönder" onayı varsa içerik değişince kapatılır.
fn cancel_confirm_if_pending(sh: &Shell) {
    let pending = sh.screen.confirm.borrow().is_some();
    if pending {
        cancel_confirm(sh);
    }
}

/// Bağlantı kopması gönderim/silme kilitlerini bırakmayı gerektirir mi?
fn release_locks_on_disconnect(sending: bool, busy: bool) -> bool {
    !sending && busy
}

/// Yalnız `NoServer` gerçek kopmadır; `Busy`/`Protocol`/`Io` geçicidir ve kilidi açmaz.
pub(super) fn is_connection_loss(err: &ClientError) -> bool {
    matches!(err, ClientError::NoServer)
}

/// Arka plan bağlantısı yokken gönderim/silme sürüyorsa kilitleri bırakır; aksi halde
/// işlem cevabı gelince temizlenecek (gönderim sürerken erken bırakılmaz).
pub fn on_status_unavailable(sh: &Shell) {
    let window_busy = sh
        .win
        .upgrade()
        .is_some_and(|w| w.global::<ScreenState>().get_busy());
    if !release_locks_on_disconnect(
        sh.screen.sending.get(),
        sh.screen.busy.get() || window_busy,
    ) {
        sync_send(sh);
        return;
    }
    if let Some(w) = sh.win.upgrade() {
        w.global::<ScreenState>().set_erasing(false);
    }
    set_busy(sh, false, 0);
    sh.info(
        crate::i18n::pick(
            "Background connection lost; the operation may have been interrupted.",
            "后台服务连接已断开，操作可能未完成。",
            "Arka plan bağlantısı koptu; işlem yarıda kalmış olabilir.",
        ),
        true,
    );
}

/// Gönderim/silme sürerken ekran düzenlemeleri kilitlidir.
fn screen_locked(sh: &Shell) -> bool {
    if sh.screen.sending.get() || sh.screen.busy.get() {
        return true;
    }
    sh.win
        .upgrade()
        .is_some_and(|w| w.global::<ScreenState>().get_busy())
}

fn set_busy(sh: &Shell, busy: bool, percent: u8) {
    let pct = percent.min(100);
    sh.screen.busy.set(busy);
    sh.screen.progress.set(pct);
    if !busy {
        sh.screen.send_start.set(None);
    }
    if let Some(w) = sh.win.upgrade() {
        let g = w.global::<ScreenState>();
        g.set_busy(busy);
        g.set_progress(f32::from(pct) / 100.0);
    }
    sync_send(sh);
}

/// Adım durumlarını, dosya özetini ve gönder çubuğu metin/tonunu eşitler.
pub(super) fn sync_send(sh: &Shell) {
    let Some(w) = sh.win.upgrade() else {
        return;
    };
    let stand = w.global::<ShellState>().get_stand() && !sh.screen.awaiting_status.get();
    sh.screen.last_stand.set(stand);
    let g = w.global::<ScreenState>();
    let ready = g.get_ready();
    let is_gif = g.get_show_gif();
    let has_media = if is_gif {
        g.get_gif_chosen()
    } else {
        g.get_has_picture()
    };
    let busy = g.get_busy();
    let (gif_computing, gif_ready) = if is_gif {
        let gif = sh.screen.gif.borrow();
        match gif.as_ref() {
            Some(s) => (s.loading, s.counts.is_some() && !s.loading),
            None => (false, false),
        }
    } else {
        (false, false)
    };
    let gif_blocked = is_gif && !gif_ready;
    g.set_gif_computing(is_gif && gif_computing);

    let steps = view::screen_steps(ready, has_media, is_gif, stand, busy || gif_blocked);
    g.set_step1_state(steps.step1);
    g.set_step2_enabled(steps.step2_enabled);
    g.set_send_enabled(steps.send_enabled);

    let slot = g.get_slot().clamp(0, SLOTS as i32 - 1) as u8;
    let slot_filled = g
        .get_thumbs()
        .row_data(usize::from(slot))
        .is_some_and(|t| t.present);
    let confirm = g.get_confirm_text();
    let raw_result = g.get_result();
    let raw_error = g.get_error();
    let (result_str, result_error) = if !raw_result.is_empty() {
        (raw_result.as_str(), g.get_result_error())
    } else if !raw_error.is_empty() {
        (raw_error.as_str(), true)
    } else {
        ("", false)
    };
    let remaining_ms = if busy && !g.get_erasing() {
        sh.screen.send_start.get().and_then(|start| {
            let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            view::remaining_ms(elapsed, sh.screen.progress.get())
        })
    } else {
        None
    };
    let (text, tone) = view::send_line(&view::SendIn {
        has_media,
        is_gif,
        stand,
        busy,
        erasing: g.get_erasing(),
        progress: sh.screen.progress.get(),
        remaining_ms,
        result: result_str,
        result_error,
        confirm: confirm.as_str(),
        slot,
        slot_filled,
    });
    g.set_send_text(text.into());
    g.set_send_tone(tone);

    let (gif_info, info) = if is_gif {
        let gif = sh.screen.gif.borrow();
        let idx = g.get_gif_quality().clamp(0, 2) as usize;
        match gif.as_ref() {
            Some(s) if g.get_gif_chosen() => {
                if s.loading {
                    let calc = crate::i18n::pick("analyzing…", "正在解析…", "hesaplanıyor…");
                    (format!("{} · {calc}", s.name), calc.into())
                } else if let Some(counts) = s.counts {
                    let count = counts[idx];
                    let ms = gif_estimate_for(s, counts)[idx];
                    let dur = view::duration_text(ms);
                    match crate::i18n::locale() {
                        crate::i18n::Locale::En => (
                            format!("{} · {count} frames", s.name),
                            format!("{count} frames · takes {dur}"),
                        ),
                        crate::i18n::Locale::ZhCn => (
                            format!("{} · {count} 帧", s.name),
                            format!("{count} 帧 · 耗时{dur}"),
                        ),
                        crate::i18n::Locale::Tr => (
                            format!("{} · {count} kare", s.name),
                            format!("{count} kare · {dur} sürer"),
                        ),
                    }
                } else {
                    (String::new(), String::new())
                }
            }
            _ => (String::new(), String::new()),
        }
    } else if let Some((pw, ph)) = sh.screen.picture_size.get() {
        (
            String::new(),
            view::file_info(pw, ph, g.get_picture_fit() == 1),
        )
    } else {
        (String::new(), String::new())
    };
    g.set_gif_info(gif_info.into());
    g.set_file_info(info.into());
}

/// Kaydedilmemiş ekran değişikliği varsa önce kaydeder (arka plan tasarımı config'ten okur).
fn submit(sh: &Rc<Shell>, req: PipeRequest) {
    let ready = sh
        .win
        .upgrade()
        .is_some_and(|w| w.global::<ScreenState>().get_ready());
    match submit_verdict(
        ready,
        sh.stand_connected(),
        sh.screen.busy.get() || sh.screen.awaiting_status.get(),
        sh.screen.sending.get(),
    ) {
        SubmitVerdict::Allow => {}
        SubmitVerdict::NoStand => {
            sh.info(
                crate::i18n::pick(
                    "Dock disconnected; action was not sent.",
                    "底座未连接，操作未发送。",
                    "Stand bağlı değil; işlem gönderilmedi.",
                ),
                true,
            );
            return;
        }
        SubmitVerdict::Busy | SubmitVerdict::NotReady => return,
    }
    sh.screen.sending.set(true);
    cancel_confirm(sh);
    if let Some(w) = sh.win.upgrade() {
        let g = w.global::<ScreenState>();
        g.set_erasing(req == PipeRequest::ScreenErase);
        g.set_error("".into());
        g.set_result("".into());
    }
    set_busy(sh, true, 0);
    let unsaved = sh.state.borrow().screen_unsaved();
    if unsaved {
        sh.save_screen_then(move |sh, ok| {
            if ok {
                transmit(sh, req);
            } else {
                sh.screen.sending.set(false);
                set_busy(sh, false, 0);
            }
        });
    } else {
        transmit(sh, req);
    }
}

fn transmit(sh: &Rc<Shell>, req: PipeRequest) {
    if !sh.stand_connected() {
        sh.screen.sending.set(false);
        set_busy(sh, false, 0);
        set_result(
            sh,
            crate::i18n::pick(
                "Upload failed: dock disconnected.",
                "发送失败：底座未连接。",
                "Gönderilemedi: stand bağlı değil.",
            ),
            true,
        );
        return;
    }
    sh.screen
        .send_start
        .set((req != PipeRequest::ScreenErase).then(Instant::now));
    sh.request(req.clone(), move |sh, res| {
        sh.screen.sending.set(false);
        // `next`: onaylanırsa yollanacak istek (sorulan onayın bayrağı işli).
        let ask = |next: PipeRequest, text: String| {
            set_busy(sh, false, 0);
            set_confirm(sh, &text);
            *sh.screen.confirm.borrow_mut() = Some(next);
        };
        match Shell::ok_data(res) {
            Err(e) => match e.strip_prefix("onay_gerekli:") {
                Some(n) => ask(
                    wear_ok(req),
                    match crate::i18n::locale() {
                        crate::i18n::Locale::En => {
                            format!("Written {n} times today; flash memory wears over time. Send anyway?")
                        }
                        crate::i18n::Locale::ZhCn => {
                            format!("今日已写入 {n} 次，频繁写入会损耗闪存寿命。确定继续发送？")
                        }
                        crate::i18n::Locale::Tr => {
                            format!("Bugün {n} kez yazıldı; bellek yıpranıyor. Yine de gönderilsin mi?")
                        }
                    },
                ),
                None => {
                    set_busy(sh, false, 0);
                    let msg = match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!("Upload failed: {e}"),
                        crate::i18n::Locale::ZhCn => format!("发送失败：{e}"),
                        crate::i18n::Locale::Tr => format!("Gönderilemedi: {e}"),
                    };
                    set_result(sh, &msg, true);
                }
            },
            Ok(d) if d["unchanged"] == true => {
                let today = sh.screen.writes_today.get();
                ask(
                    force_same(req),
                    match crate::i18n::locale() {
                        crate::i18n::Locale::En => format!(
                            "This content was already uploaded and was skipped ({today} writes today). Send anyway?"
                        ),
                        crate::i18n::Locale::ZhCn => format!(
                            "底座上已是相同内容，本次已跳过写入（今日已写 {today} 次）。确定重新发送？"
                        ),
                        crate::i18n::Locale::Tr => format!(
                            "Bu içerik zaten gönderilmişti, yazılmadı (bugün {today} yazma). Yine de gönderilsin mi?"
                        ),
                    },
                )
            }
            Ok(d) => {
                let warnings: Vec<String> =
                    serde_json::from_value(d["warnings"].clone()).unwrap_or_default();
                if !warnings.is_empty() {
                    sh.info(warnings.join(" · "), true);
                }
                poll(sh);
            }
        }
    });
}

fn poll(sh: &Rc<Shell>) {
    let visible = sh
        .win
        .upgrade()
        .is_some_and(|w| w.global::<ShellState>().get_page() == PAGE);
    if (!visible && !sh.screen.awaiting_status.get())
        || !sh.background_running.get()
        || sh.screen.polling.replace(true)
    {
        return;
    }
    sh.request(PipeRequest::ScreenStatus, |sh, res| {
        sh.screen.polling.set(false);
        if sh.screen.repoll.replace(false) {
            poll(sh);
            return;
        }
        match res {
            Err(e) if is_connection_loss(&e) => on_status_unavailable(sh),
            other => {
                let status = Shell::ok_data(other)
                    .ok()
                    .and_then(|d| serde_json::from_value::<ScreenStatus>(d).ok());
                if let Some(status) = status {
                    apply_status(sh, status);
                }
            }
        }
    });
}

fn apply_status(sh: &Shell, st: ScreenStatus) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    sh.screen.writes_today.set(st.writes_today);
    g.set_write_info(write_info(&st).into());
    update_thumbs(sh, &g, &st);
    if sh.screen.sending.get() {
        finish_status_sync(sh, &win);
        return;
    }
    let finished = sh.screen.busy.get() && !st.busy;
    let erased = g.get_erasing();
    g.set_erasing(st.erasing);
    set_busy(sh, st.busy, st.progress);
    finish_status_sync(sh, &win);
    if finished && st.error.is_none() {
        let done = if erased {
            crate::i18n::pick("Screen cleared.", "底座屏幕已清空。", "Ekran temizlendi.")
        } else {
            crate::i18n::pick(
                "✓ Sent. Press the dock button to switch to the image screen.",
                "✓ 已发送。按底座底部按键可切换到自定义画面。",
                "✓ Gönderildi. Standın tuşuyla resim ekranına geçin.",
            )
        };
        set_result(sh, done, false);
    }
    g.set_error(st.error.or(st.warning).unwrap_or_default().into());
    sync_send(sh);
}

fn write_info(st: &ScreenStatus) -> String {
    match crate::i18n::locale() {
        crate::i18n::Locale::En => {
            format!("{} writes today · {} total.", st.writes_today, st.writes_total)
        }
        crate::i18n::Locale::ZhCn => {
            format!("今日已写 {} 次 · 累计 {} 次。", st.writes_today, st.writes_total)
        }
        crate::i18n::Locale::Tr => {
            format!("Bugün {} yazma · toplam {}.", st.writes_today, st.writes_total)
        }
    }
}

/// Küçük resimleri yalnızca dosyalar değiştiyse yeniden okur.
fn update_thumbs(sh: &Shell, g: &ScreenState<'_>, st: &ScreenStatus) {
    let paths: Vec<Option<&str>> = st
        .layers
        .iter()
        .chain(std::iter::once(&st.gif))
        .map(Option::as_deref)
        .collect();
    let stamps: Vec<Option<(u64, SystemTime)>> = paths
        .iter()
        .map(|p| {
            let m = std::fs::metadata((*p)?).ok()?;
            Some((m.len(), m.modified().ok()?))
        })
        .collect();
    if *sh.screen.thumbs.borrow() != stamps {
        set_thumbs(g, &paths);
        *sh.screen.thumbs.borrow_mut() = stamps;
        suggest_slot(sh, g, false);
    }
}

/// Katman 1-5 ve GIF için küçük resimler.
fn set_thumbs(g: &ScreenState<'_>, paths: &[Option<&str>]) {
    let thumbs: Vec<ScreenThumb> = (0..6)
        .map(|i| {
            let image = paths
                .get(i)
                .copied()
                .flatten()
                .and_then(|p| apex_screen::load_image(Path::new(p)).ok());
            ScreenThumb {
                label: if i < 5 {
                    format!("Yuva {}", i + 1).into()
                } else {
                    "GIF".into()
                },
                present: image.is_some(),
                image: image.map_or_else(Image::default, |img| {
                    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        img.as_raw(),
                        img.width(),
                        img.height(),
                    );
                    Image::from_rgba8(buffer)
                }),
            }
        })
        .collect();
    g.set_thumbs(ModelRc::new(VecModel::from(thumbs)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_sets_only_its_own_flag() {
        let req = |force_same, wear_ok| PipeRequest::ScreenSend {
            design: "Pano".into(),
            layer: 0,
            force_same,
            wear_ok,
        };
        assert_eq!(force_same(req(false, false)), req(true, false));
        assert_eq!(wear_ok(req(false, false)), req(false, true));
        assert_eq!(wear_ok(force_same(req(false, false))), req(true, true));
    }

    #[test]
    fn default_slot_prefers_first_empty_and_skips_dashboard() {
        let mut filled = [true, false, false, false, false];
        assert_eq!(default_slot(filled, None, Some(0)), 1);
        assert_eq!(default_slot(filled, Some(1), None), 2);
        filled = [true; SLOTS];
        assert_eq!(default_slot(filled, None, Some(3)), 3);
        assert_eq!(default_slot(filled, None, None), 0);
        assert_eq!(default_slot(filled, Some(0), Some(0)), 1);
    }

    #[test]
    fn fit_choice_maps_both_ways() {
        assert_eq!(fit_of(0), Fit::Cover);
        assert_eq!(fit_of(1), Fit::Contain);
        assert_eq!(choice_of(Fit::Contain), 1);
        assert_eq!(choice_of(Fit::Cover), 0);
    }

    #[test]
    fn gif_quality_maps_and_defaults_by_frame_count() {
        assert_eq!(quality_of(0), GifQuality::Fast);
        assert_eq!(quality_of(1), GifQuality::Balanced);
        assert_eq!(quality_of(2), GifQuality::Full);
        assert_eq!(quality_of(99), GifQuality::Full);
        assert_eq!(quality_index(GifQuality::Fast), 0);
        assert_eq!(quality_index(GifQuality::Balanced), 1);
        assert_eq!(quality_index(GifQuality::Full), 2);
        assert_eq!(default_gif_quality(1), GifQuality::Full);
        assert_eq!(default_gif_quality(60), GifQuality::Full);
        assert_eq!(default_gif_quality(61), GifQuality::Balanced);
        assert_eq!(default_gif_quality(194), GifQuality::Balanced);
    }

    #[test]
    fn initial_gif_quality_matches_frame_count_before_decode() {
        fn make_gif(frames: usize) -> Vec<u8> {
            let mut b = Vec::new();
            b.extend_from_slice(b"GIF89a");
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&[0xF0, 0, 0, 0, 0, 0, 255, 255, 255]);
            for _ in 0..frames {
                b.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x4C, 0x01, 0]);
            }
            b.push(0x3B);
            b
        }
        let dir = std::env::temp_dir().join(format!("apx-gif-init-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let short = dir.join("short.gif");
        let long = dir.join("long.gif");
        let broken = dir.join("broken.gif");
        std::fs::write(&short, make_gif(60)).unwrap();
        std::fs::write(&long, make_gif(61)).unwrap();
        std::fs::write(&broken, b"not-a-gif").unwrap();

        assert_eq!(initial_gif_quality(&short), GifQuality::Full);
        assert_eq!(initial_gif_quality(&long), GifQuality::Balanced);
        assert_eq!(initial_gif_quality(&broken), GifQuality::Balanced);
        assert_eq!(initial_gif_quality(&dir.join("missing.gif")), GifQuality::Balanced);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gif_estimates_follow_contain_zoom() {
        let source = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        };
        let small = gif_estimate_ms(Some(source), (2, 1), Fit::Contain, 100, 0, 0, [95, 95, 95]);
        let large = gif_estimate_ms(Some(source), (2, 1), Fit::Contain, 200, 0, 0, [95, 95, 95]);
        // 2×1 görsel Contain %100'de 128×64'ü, %200'de 128×128'i kaplar.
        assert!(large[0] > small[0], "{small:?} → {large:?}");
        assert_eq!(small, [small[0]; 3]);
        // Tam ekran (None) her yakınlaştırmada aynı kalır.
        let full = gif_estimate_ms(None, (2, 1), Fit::Contain, 100, 0, 0, [95, 95, 95]);
        assert_eq!(full, [apex_screen::duration_ms_for(95, Rect::FULL); 3]);
    }

    #[test]
    fn stale_gif_events_are_rejected() {
        assert!(gif_event_matches(2, 2, Some("a.gif"), "a.gif"));
        assert!(!gif_event_matches(3, 2, Some("a.gif"), "a.gif"));
        assert!(!gif_event_matches(2, 2, Some("b.gif"), "a.gif"));
        assert!(!gif_event_matches(2, 2, None, "a.gif"));
    }

    #[test]
    fn picture_label_hides_copy_names() {
        assert_eq!(picture_label(Some("a.png"), "x/img-1.png"), "a.png");
        assert_eq!(picture_label(None, "x/img-1.png"), "Kayıtlı resim");
        assert_eq!(picture_label(None, "x/kedi.png"), "kedi.png");
    }

    #[test]
    fn write_info_is_short_summary() {
        let st = ScreenStatus {
            writes_today: 3,
            writes_total: 12,
            ..ScreenStatus::default()
        };
        assert_eq!(write_info(&st), "Bugün 3 yazma · toplam 12.");
    }

    #[test]
    fn submit_verdict_checks_ready_busy_and_stand() {
        assert_eq!(submit_verdict(false, true, false, false), SubmitVerdict::NotReady);
        assert_eq!(submit_verdict(true, true, true, false), SubmitVerdict::Busy);
        assert_eq!(submit_verdict(true, true, false, true), SubmitVerdict::Busy);
        assert_eq!(submit_verdict(true, false, true, false), SubmitVerdict::Busy);
        assert_eq!(submit_verdict(true, false, false, false), SubmitVerdict::NoStand);
        assert_eq!(submit_verdict(true, true, false, false), SubmitVerdict::Allow);
    }

    #[test]
    fn media_drop_decision_blocks_while_busy() {
        // Başka sayfada ya da hazır değilken bırakılan dosya yok sayılır.
        assert_eq!(media_drop_decision(false, true, false, true), MediaDrop::Ignore);
        assert_eq!(media_drop_decision(true, false, false, true), MediaDrop::Ignore);
        assert_eq!(media_drop_decision(false, true, true, true), MediaDrop::Ignore);
        // Gönderim/silme sürerken desteklenen veya desteklenmeyen tüm bırakmalar engellenir.
        assert_eq!(media_drop_decision(true, true, true, true), MediaDrop::Busy);
        assert_eq!(media_drop_decision(true, true, true, false), MediaDrop::Busy);
        // Boştayken normal uzantı denetimi.
        assert_eq!(media_drop_decision(true, true, false, false), MediaDrop::Unsupported);
        assert_eq!(media_drop_decision(true, true, false, true), MediaDrop::Accept);
        assert!(is_screen_busy(true, false));
        assert!(is_screen_busy(false, true));
        assert!(!is_screen_busy(false, false));
        assert_ne!(busy_media_message(false), busy_media_message(true));
    }

    #[test]
    fn disconnect_and_gif_done_decisions() {
        assert!(is_connection_loss(&ClientError::NoServer));
        assert!(!is_connection_loss(&ClientError::Io("kapandı".into())));
        assert!(!is_connection_loss(&ClientError::Busy));
        assert!(!is_connection_loss(&ClientError::Protocol("x".into())));
        assert!(release_locks_on_disconnect(false, true));
        assert!(!release_locks_on_disconnect(true, true));
        assert!(!release_locks_on_disconnect(false, false));
        assert_eq!(gif_done_action(2, true), GifDoneAction::Apply);
        assert_eq!(gif_done_action(1, false), GifDoneAction::SwitchToStatic);
        assert_eq!(gif_done_action(1, true), GifDoneAction::RejectLocked);
    }

    use super::super::test_platform::init as init_test_platform;

    fn test_shell_with_pipe(win: &AppWindow, pipe_name: String) -> Rc<Shell> {
        use super::super::bridge::Bridge;
        Rc::new(Shell {
            win: win.as_weak(),
            bridge: Bridge::start(pipe_name, |_| {}),
            state: RefCell::new(EditState::default()),
            loaded: Cell::new(false),
            loading: Cell::new(false),
            saving: Cell::new(false),
            save_gen: Cell::new(0),
            background_running: Cell::new(false),
            status_failed: Cell::new(false),
            active_profile: RefCell::new(String::new()),
            pending: RefCell::new(std::collections::HashMap::new()),
            next_id: Cell::new(0),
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
        })
    }

    fn test_shell(win: &AppWindow) -> Rc<Shell> {
        test_shell_with_pipe(
            win,
            format!(r"\\.\pipe\apexpanel-screen-test-{}", std::process::id()),
        )
    }

    fn set_shell(sh: Option<Rc<Shell>>) {
        super::super::SHELL.with(|s| *s.borrow_mut() = sh);
    }

    fn install_gif(sh: &Shell, win: &AppWindow, path: &str) -> u64 {
        let gen = sh
            .screen
            .gif_gen
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        *sh.screen.gif.borrow_mut() = Some(GifState {
            path: path.to_string(),
            name: "gif".into(),
            first: None,
            source_rect: None,
            counts: None,
            loading: true,
            fit: Fit::Contain,
            zoom: 100,
            offset_x: 0,
            offset_y: 0,
        });
        let g = win.global::<ScreenState>();
        g.set_gif_chosen(true);
        g.set_show_gif(true);
        g.set_gif_computing(true);
        gen
    }

    fn one_frame_analysis() -> apex_screen::GifAnalysis {
        apex_screen::GifAnalysis {
            first: RgbaImage::new(1, 1),
            source_rect: None,
            counts: [1, 1, 1],
            source_frames: 1,
        }
    }

    #[test]
    fn unavailable_status_releases_locks_only_without_sending() {
        init_test_platform();
        let win = AppWindow::new().unwrap();
        let sh = test_shell(&win);
        let g = win.global::<ScreenState>();
        sh.screen.busy.set(true);
        sh.screen.progress.set(55);
        sh.screen.send_start.set(Some(Instant::now()));
        g.set_busy(true);
        g.set_progress(0.55);
        g.set_erasing(true);
        on_status_unavailable(&sh);
        assert!(!sh.screen.busy.get());
        assert_eq!(sh.screen.progress.get(), 0);
        assert!(sh.screen.send_start.get().is_none());
        assert!(!g.get_busy());
        assert!(!g.get_erasing());
        assert!(sh.banner.borrow().0.contains("bağlantı"));

        // Gönderim sürerken kilitler erken bırakılmaz.
        sh.screen.sending.set(true);
        sh.screen.busy.set(true);
        g.set_busy(true);
        g.set_erasing(true);
        on_status_unavailable(&sh);
        assert!(sh.screen.busy.get());
        assert!(g.get_busy());
        assert!(g.get_erasing());
    }

    #[test]
    fn gif_error_clears_selection_and_shows_turkish_message() {
        init_test_platform();
        let win = AppWindow::new().unwrap();
        let sh = test_shell(&win);
        let g = win.global::<ScreenState>();
        let path = "bozuk.gif";
        let gen = install_gif(&sh, &win, path);
        set_shell(Some(sh.clone()));
        apply_gif_event(GifEvent::Done {
            gen,
            path: path.into(),
            result: Err("GIF dosyası bozuk veya desteklenmeyen biçimde: 'bozuk.gif'".into()),
        });
        set_shell(None);
        assert!(sh.screen.gif.borrow().is_none());
        assert!(!g.get_show_gif());
        assert!(!g.get_gif_chosen());
        assert!(!g.get_gif_computing());
        assert!(sh.banner.borrow().0.contains("GIF açılamadı"));
        assert!(sh.banner.borrow().1);
    }

    #[test]
    fn single_frame_gif_respects_lock_and_failed_switch_clears_computing() {
        init_test_platform();
        let win = AppWindow::new().unwrap();
        let sh = test_shell(&win);
        let g = win.global::<ScreenState>();
        let path = "tek.gif";
        let gen = install_gif(&sh, &win, path);
        sh.screen.busy.set(true);
        g.set_busy(true);
        set_shell(Some(sh.clone()));
        apply_gif_event(GifEvent::Done {
            gen,
            path: path.into(),
            result: Ok(one_frame_analysis()),
        });
        assert!(sh.screen.gif.borrow().is_none());
        assert!(!g.get_show_gif(), "kilitliyken sabit resme geçilmemeli");
        assert!(!g.get_gif_chosen());
        assert!(sh.banner.borrow().0.contains("sürüyor"));
        assert!(g.get_busy(), "silme/gönderim kilidi sürmeli");

        // Kilit kalktı; dosyası kaybolan tek kareli GIF sabit resme dönemez,
        // "hesaplanıyor…" ve Akıcılık kilidi kalmamalı.
        sh.screen.busy.set(false);
        g.set_busy(false);
        let missing = std::env::temp_dir().join(format!("apexpanel-yok-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&missing);
        let path2 = missing.to_string_lossy().into_owned();
        *sh.screen.gif.borrow_mut() = None;
        let gen2 = install_gif(&sh, &win, &path2);
        apply_gif_event(GifEvent::Done {
            gen: gen2,
            path: path2,
            result: Ok(one_frame_analysis()),
        });
        set_shell(None);
        assert!(sh.screen.gif.borrow().is_none());
        assert!(!g.get_show_gif());
        assert!(!g.get_gif_chosen());
        assert!(!g.get_gif_computing());
        assert_eq!(g.get_file_info().as_str(), "");
        assert!(sh.banner.borrow().1);
    }

    #[test]
    fn transient_status_errors_keep_locks_and_only_noserver_releases() {
        init_test_platform();
        let win = AppWindow::new().unwrap();
        let sh = test_shell(&win);
        let g = win.global::<ScreenState>();
        win.global::<ShellState>().set_page(PAGE);
        sh.screen.busy.set(true);
        sh.screen.progress.set(42);
        sh.screen.send_start.set(Some(Instant::now()));
        g.set_busy(true);
        g.set_progress(0.42);
        g.set_erasing(true);

        for err in [
            ClientError::Busy,
            ClientError::Protocol("zaman aşımı".into()),
            ClientError::Io("bağlantı kapandı".into()),
        ] {
            sh.handle_status(Err(err));
            assert!(sh.screen.busy.get(), "geçici hata kilidi açmamalı");
            assert_eq!(sh.screen.progress.get(), 42);
            assert!(sh.screen.send_start.get().is_some());
            assert!(g.get_busy());
            assert!(g.get_erasing());
            assert!(sh.banner.borrow().0.is_empty());
        }

        sh.handle_status(Err(ClientError::NoServer));
        assert!(!sh.screen.busy.get());
        assert_eq!(sh.screen.progress.get(), 0);
        assert!(sh.screen.send_start.get().is_none());
        assert!(!g.get_busy());
        assert!(!g.get_erasing());
        assert!(sh.banner.borrow().0.contains("bağlantı"));
    }

    #[test]
    fn status_recovery_repolls_screen_and_blocks_send_and_erase_until_reply() {
        use crate::ipc::PipeResponse;
        use crate::pipe::spawn;
        use std::sync::mpsc;

        init_test_platform();
        let pipe_name = format!(r"\\.\pipe\apexpanel-screen-recover-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let mut srv = spawn(&pipe_name, move |req| {
            let _ = tx.send(req);
            PipeResponse::from_data(Ok(ScreenStatus::default()))
        })
        .unwrap();

        let win = AppWindow::new().unwrap();
        let sh = test_shell_with_pipe(&win, pipe_name);
        sh.loaded.set(true);
        sh.state.borrow_mut().dirty = true;
        win.global::<ShellState>().set_page(PAGE);
        let g = win.global::<ScreenState>();
        g.set_ready(true);
        g.set_has_picture(true);

        let ok_status = || StatusData {
            connected: true,
            via_receiver: Some(true),
            mouse_awake: true,
            ..Default::default()
        };

        // Hata durumuna geç, ardından Ok'a dön.
        sh.handle_status(Err(ClientError::NoServer));
        sh.handle_status(Ok(ok_status()));

        // ScreenStatus cevabı gelmeden Gönder/Sil kapalı kalmalı ve yoklama hemen gitmeli.
        assert!(sh.screen.awaiting_status.get());
        assert!(sh.screen.polling.get());
        assert!(
            !win.global::<ShellState>().get_stand(),
            "Sil düğmesi için ShellState.stand cevap gelene dek kapalı kalmalı"
        );
        assert!(!g.get_send_enabled(), "Gönder cevap gelene dek kapalı kalmalı");
        assert_eq!(
            submit_verdict(
                true,
                sh.stand_connected(),
                sh.screen.busy.get() || sh.screen.awaiting_status.get(),
                sh.screen.sending.get(),
            ),
            SubmitVerdict::Busy
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_screen_status = false;
        while Instant::now() < deadline {
            if let Ok(req) = rx.recv_timeout(Duration::from_millis(200)) {
                if req == PipeRequest::ScreenStatus {
                    saw_screen_status = true;
                    break;
                }
            }
        }
        assert!(saw_screen_status, "Ok'a dönüşte ScreenStatus hemen yoklanmalı");

        // Cevap meşgul gelirse Gönder/Sil kilitli kalır.
        apply_status(
            &sh,
            ScreenStatus {
                busy: true,
                erasing: true,
                progress: 35,
                ..Default::default()
            },
        );
        assert!(!sh.screen.awaiting_status.get());
        assert!(g.get_busy());
        assert!(g.get_erasing());
        assert!(!g.get_send_enabled());

        // İkinci hata -> Ok dönüşünde cevap boşta gelirse Gönder/Sil yeniden etkinleşir.
        sh.screen.polling.set(false);
        sh.handle_status(Err(ClientError::Busy));
        sh.handle_status(Ok(ok_status()));
        assert!(sh.screen.awaiting_status.get());
        assert!(!win.global::<ShellState>().get_stand());
        assert!(!g.get_send_enabled());
        apply_status(&sh, ScreenStatus::default());
        assert!(!sh.screen.awaiting_status.get());
        assert!(!g.get_busy());
        assert!(win.global::<ShellState>().get_stand());
        assert!(g.get_send_enabled());

        drop(sh);
        srv.stop();
    }
}
