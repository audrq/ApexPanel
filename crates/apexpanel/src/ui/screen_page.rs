//! "Ekran" sayfasının Slint ↔ `EditState` bağlantısı: tuval (`apex_screen` ile, arka plan
//! parçasının çizdiği kodla), tasarım düzenleme, gönderme ve ilerleme yoklaması.

use super::model::{Drag, EditState};
use super::{filedlg, AppWindow, ScreenState, ScreenThumb, Shell};
use crate::ipc::{PipeRequest, ScreenStatus, StatusData};
use apex_screen::{Background, Design, Fit, Renderer, Values, WidgetKind};
use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// `app.slint` sayfa listesindeki sıra.
const PAGE: i32 = 3;
const KINDS: [(WidgetKind, &str); 7] = [
    (WidgetKind::BatteryPercent, "Pil yüzdesi"),
    (WidgetKind::BatteryBar, "Pil çubuğu"),
    (WidgetKind::Dpi, "DPI"),
    (WidgetKind::Profile, "Profil adı"),
    (WidgetKind::Date, "Tarih"),
    (WidgetKind::Text, "Metin"),
    (WidgetKind::Image, "Resim"),
];
const FITS: [Fit; 3] = [Fit::Contain, Fit::Cover, Fit::Stretch];
/// Elle gönderimde sabit resmin katmanı (standda tek resim ekranı var).
const LAYER: u8 = 0;

/// Sayfanın config'e girmeyen durumu.
#[derive(Default)]
pub struct View {
    renderer: RefCell<Option<Renderer>>,
    /// Son bilinen pil/DPI/profil (fare uyurken korunur).
    live: RefCell<Values>,
    drag: Cell<Option<Drag>>,
    /// Onay bekleyen gönderim.
    confirm: RefCell<Option<PipeRequest>>,
    gif: RefCell<Option<String>>,
    /// Seçilen resmin asıl adı (config'teki yol kopyaya döner).
    picture_name: RefCell<Option<String>>,
    /// Gönderme isteği cevap bekliyor; bu sırada gelen ilerleme eskidir.
    sending: Cell<bool>,
    busy: Cell<bool>,
    polling: Cell<bool>,
    ticks: Cell<u32>,
    writes_today: Cell<u32>,
    thumbs: RefCell<Vec<Option<(u64, SystemTime)>>>,
    timer: slint::Timer,
}

pub fn install(sh: &Rc<Shell>, win: &AppWindow) {
    let g = win.global::<ScreenState>();
    set_thumbs(&g, &[]);

    let s = sh.clone();
    g.on_shown(move || {
        draw(&s);
        poll(&s);
    });

    let s = sh.clone();
    g.on_canvas_pressed(move |x, y| {
        let bounds = bounds(&s);
        let drag = s
            .state
            .borrow_mut()
            .screen_press(x.floor() as i32, y.floor() as i32, &bounds);
        s.screen.drag.set(drag);
        s.refresh_all();
    });
    let s = sh.clone();
    g.on_canvas_dragged(move |dx, dy| {
        let Some(drag) = s.screen.drag.get() else {
            return;
        };
        s.state
            .borrow_mut()
            .screen_drag(drag, dx.round() as i32, dy.round() as i32);
        redraw(&s);
    });
    let s = sh.clone();
    g.on_canvas_released(move || {
        if s.screen.drag.take().is_some() {
            s.refresh_all();
        }
    });
    let s = sh.clone();
    g.on_committed(move || s.refresh_all());

    let s = sh.clone();
    g.on_design_selected(move |i| edit(&s, |st| st.select_design(i.max(0) as usize)));
    let s = sh.clone();
    g.on_design_new(move || edit(&s, EditState::new_design));
    let s = sh.clone();
    g.on_design_copy(move || edit(&s, EditState::copy_design));
    let s = sh.clone();
    g.on_design_delete(move || edit(&s, EditState::delete_design));
    let s = sh.clone();
    g.on_design_rename(move |name| {
        let res = s.state.borrow_mut().rename_design(&name);
        match res {
            Ok(()) => s.refresh_all(),
            Err(e) => s.info(e, true),
        }
    });

    let s = sh.clone();
    g.on_widget_selected(move |i| edit(&s, |st| st.screen_widget = usize::try_from(i).ok()));
    let s = sh.clone();
    g.on_widget_delete(move || edit(&s, EditState::delete_widget));
    let s = sh.clone();
    g.on_widget_add(move |i| {
        let Some(&(kind, _)) = KINDS.get(i.max(0) as usize) else {
            return;
        };
        let text = match kind {
            WidgetKind::Image => match pick_image(&s) {
                Some(path) => path,
                None => return,
            },
            WidgetKind::Text => "Metin".into(),
            _ => String::new(),
        };
        edit(&s, |st| st.add_widget(kind, text));
    });
    let s = sh.clone();
    g.on_widget_geometry(move |x, y, size| {
        edit(&s, |st| {
            st.edit_widget(|w| {
                w.x = x.clamp(-1000, 127) as i16;
                w.y = y.clamp(-1000, 127) as i16;
                w.size = size.clamp(8, 96) as u8;
            })
        })
    });
    let s = sh.clone();
    g.on_widget_color(move |r, g, b| {
        s.state
            .borrow_mut()
            .edit_widget(|w| w.color = color(r, g, b));
        redraw(&s);
    });
    let s = sh.clone();
    g.on_widget_text_edited(move |text| {
        s.state
            .borrow_mut()
            .edit_widget(|w| w.text = text.to_string());
        redraw(&s);
    });
    let s = sh.clone();
    g.on_widget_image_pick(move || {
        if let Some(path) = pick_image(&s) {
            edit(&s, |st| st.edit_widget(|w| w.text = path));
        }
    });

    let s = sh.clone();
    g.on_bg_color(move |r, g, b| {
        s.state
            .borrow_mut()
            .edit_design(|d| d.background.color = color(r, g, b));
        redraw(&s);
    });
    let s = sh.clone();
    g.on_bg_image_pick(move || {
        if let Some(path) = pick_image(&s) {
            set_background(&s, path);
        }
    });
    let s = sh.clone();
    g.on_bg_image_clear(move || edit(&s, |st| st.edit_design(|d| d.background.image = None)));
    let s = sh.clone();
    g.on_bg_fit_selected(move |i| {
        if let Some(&fit) = FITS.get(i.max(0) as usize) {
            edit(&s, |st| st.edit_design(|d| d.background.fit = fit));
        }
    });
    let s = sh.clone();
    g.on_bg_zoomed(move |z| {
        s.state
            .borrow_mut()
            .edit_design(|d| d.background.zoom = z.round().clamp(100.0, 800.0) as u16);
        redraw(&s);
    });
    let s = sh.clone();
    g.on_bg_centered(move || {
        edit(&s, |st| {
            st.edit_design(|d| {
                d.background.offset_x = 0;
                d.background.offset_y = 0;
            })
        })
    });

    let s = sh.clone();
    g.on_send(move || {
        let design = s.state.borrow().design().map(|d| d.name.clone());
        if let Some(design) = design {
            send_design(&s, design);
        }
    });
    let s = sh.clone();
    g.on_send_picture(move || {
        let design = {
            let st = s.state.borrow();
            st.picture_index()
                .map(|i| st.cfg.screen.designs[i].name.clone())
        };
        if let Some(design) = design {
            send_design(&s, design);
        }
    });
    let s = sh.clone();
    g.on_send_confirmed(move || {
        let req = s.screen.confirm.borrow_mut().take();
        if let Some(req) = req {
            submit(&s, req);
        }
    });
    let s = sh.clone();
    g.on_send_cancelled(move || cancel_confirm(&s));

    let s = sh.clone();
    g.on_auto_changed(move |on, design, layer, minutes| {
        let was_on = s.state.borrow().cfg.screen.auto_design.is_some();
        edit(&s, |st| {
            st.edit_screen(|c| {
                c.auto_design = c
                    .designs
                    .get(design.max(0) as usize)
                    .filter(|_| on)
                    .map(|d| d.name.clone());
                c.auto_layer = layer.clamp(0, 4) as u8;
                c.auto_min_minutes = minutes.max(0) as u32;
            })
        });
        if on && !was_on {
            s.info(
                "Uyarı: otomatik güncelleme ekranın kalıcı belleğine kendiliğinden yazar ve \
                 ömrünü kısaltır (günde en çok 24 kez). \"Kaydet\" ile etkinleşir.",
                true,
            );
        }
    });
    let s = sh.clone();
    g.on_clock_sync_toggled(move |on| edit(&s, |st| st.edit_screen(|c| c.clock_sync = on)));
    let s = sh.clone();
    g.on_clock_now(move || {
        s.request(PipeRequest::ClockSync, |sh, res| {
            match Shell::ok_data(res) {
                Ok(_) => sh.info("Standın saati eşitlendi.", false),
                Err(e) => sh.info(format!("Saat eşitlenemedi: {e}"), true),
            }
        });
    });

    let s = sh.clone();
    g.on_media_pick(move || {
        if let Some(path) = filedlg::pick_media(filedlg::active_window()) {
            choose_media(&s, path);
        }
    });
    let s = sh.clone();
    g.on_erase(move || submit(&s, PipeRequest::ScreenErase));
    // GIF'te sığdırma gönderirken okunur; resimde tasarıma yazılır.
    let s = sh.clone();
    g.on_picture_fit_selected(move |choice| {
        cancel_confirm(&s);
        let Some(w) = s.win.upgrade() else {
            return;
        };
        if !w.global::<ScreenState>().get_show_gif() {
            edit(&s, |st| {
                if let Some(i) = st.picture_index() {
                    st.edit_screen(|c| c.designs[i].background.fit = fit_of(choice));
                }
            });
        }
    });
    let s = sh.clone();
    g.on_gif_send(move || {
        let path = s.screen.gif.borrow().clone();
        let (Some(path), Some(w)) = (path, s.win.upgrade()) else {
            return;
        };
        let fit = fit_of(w.global::<ScreenState>().get_picture_fit());
        submit(
            &s,
            PipeRequest::ScreenSendGif {
                path,
                fit,
                force_same: false,
                wear_ok: false,
            },
        );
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
            // Yükleme sürerken her vuruşta, boşta 3 saniyede bir.
            if s.screen.busy.get() || ticks.is_multiple_of(6) {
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

    let names: Vec<SharedString> = cfg.designs.iter().map(|d| d.name.as_str().into()).collect();
    if !g.get_designs().iter().eq(names.iter().cloned()) {
        // Liste aynıyken model değişmez: açılır kutuların seçimi sıfırlanmasın.
        g.set_designs(ModelRc::new(VecModel::from(names)));
    }
    let index = st.design_index().map_or(-1, |i| i as i32);
    g.set_design_index(index);
    let design = st.design();
    g.set_design_name(design.map_or("", |d| &d.name).into());

    let labels: Vec<SharedString> = design
        .map(|d| d.widgets.iter().map(widget_label).collect())
        .unwrap_or_default();
    g.set_widgets(ModelRc::new(VecModel::from(labels)));
    let widget = st.widget();
    g.set_widget_index(widget.map_or(-1, |(i, _)| i as i32));
    if let Some((_, w)) = widget {
        g.set_widget_kind(KINDS.iter().position(|k| k.0 == w.kind).unwrap_or(0) as i32);
        g.set_widget_x(w.x.into());
        g.set_widget_y(w.y.into());
        g.set_widget_size(w.size.clamp(8, 96).into());
        g.set_widget_r(w.color[0].into());
        g.set_widget_g(w.color[1].into());
        g.set_widget_b(w.color[2].into());
        g.set_widget_text(w.text.as_str().into());
    }
    if let Some(d) = design {
        let bg = &d.background;
        g.set_bg_r(bg.color[0].into());
        g.set_bg_g(bg.color[1].into());
        g.set_bg_b(bg.color[2].into());
        g.set_has_bg_image(bg.image.is_some());
        g.set_bg_name(file_name(bg.image.as_deref().unwrap_or_default()).into());
        g.set_bg_fit(FITS.iter().position(|&f| f == bg.fit).unwrap_or(0) as i32);
        g.set_bg_zoom(bg.zoom.clamp(100, 800).into());
    }

    g.set_auto_on(cfg.auto_design.is_some());
    let auto = cfg
        .auto_design
        .as_deref()
        .and_then(|n| cfg.designs.iter().position(|d| d.name == n));
    g.set_auto_design(auto.map_or(index, |i| i as i32));
    g.set_auto_layer(cfg.auto_layer.into());
    g.set_auto_minutes(cfg.auto_min_minutes as i32);
    g.set_clock_sync(cfg.clock_sync);
    let picture = st.picture_index().map(|i| &cfg.designs[i].background);
    let image = picture.and_then(|bg| bg.image.as_deref());
    g.set_has_picture(image.is_some());
    let name = image.map(|p| picture_label(sh.screen.picture_name.borrow().as_deref(), p));
    g.set_picture_name(name.unwrap_or_default().into());
    if let Some(bg) = picture.filter(|bg| bg.image.is_some()) {
        if !g.get_show_gif() {
            g.set_picture_fit(choice_of(bg.fit));
        }
    }

    draw_with(sh, win, st);
}

/// Config yerine geçince geçersiz kalan durumlar.
pub fn reset_transient(sh: &Shell, win: &AppWindow) {
    sh.screen.drag.set(None);
    sh.screen.confirm.borrow_mut().take();
    win.global::<ScreenState>().set_confirm_text("".into());
}

/// Arka planın durum cevabından canlı değerleri alır; bilinmeyen değer eskisini silmez.
pub fn on_status(sh: &Shell, st: &StatusData) {
    let changed = {
        let mut live = sh.screen.live.borrow_mut();
        let old = live.clone();
        live.battery = st.battery.or(live.battery);
        live.dpi = st
            .dpi_stages
            .get(usize::from(st.active_stage))
            .copied()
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
}

fn edit(sh: &Shell, f: impl FnOnce(&mut EditState)) {
    f(&mut sh.state.borrow_mut());
    sh.refresh_all();
}

/// Sürükleme ve kaydırıcı sırasında: yalnızca tuval ve "kaydedilmedi" durumu.
fn redraw(sh: &Shell) {
    if let Some(w) = sh.win.upgrade() {
        w.set_dirty(sh.state.borrow().dirty);
    }
    draw(sh);
}

fn draw(sh: &Shell) {
    if let Some(win) = sh.win.upgrade() {
        draw_with(sh, &win, &sh.state.borrow());
    }
}

/// Tuvali ve seçim çerçevesini çizer (sayfa görünmüyorsa atlanır: yazı tipi yüklenmesin).
fn draw_with(sh: &Shell, win: &AppWindow, st: &EditState) {
    if win.get_current_page() != PAGE {
        return;
    }
    let g = win.global::<ScreenState>();
    let mut slot = sh.screen.renderer.borrow_mut();
    if slot.is_none() {
        match Renderer::new() {
            Ok(r) => *slot = Some(r),
            Err(e) => {
                g.set_warning(e.into());
                return;
            }
        }
    }
    let Some(renderer) = slot.as_mut() else {
        return;
    };
    let values = sh.screen.live.borrow();
    let picture = st
        .picture_index()
        .map(|i| &st.cfg.screen.designs[i])
        .filter(|d| d.background.image.is_some());
    let (picture, warning) =
        picture.map_or_else(Default::default, |d| render(renderer, d, &values));
    g.set_picture(picture);
    g.set_picture_warning(warning.into());
    let Some(design) = st.design() else {
        g.set_canvas(Image::default());
        g.set_has_selection(false);
        g.set_warning("Henüz tasarım yok. \"Yeni\" ile oluşturun.".into());
        return;
    };
    let (canvas, warning) = render(renderer, design, &values);
    g.set_canvas(canvas);
    g.set_warning(warning.into());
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

/// Seçilen resmin gösterilecek adı; kopyalanmış dosyanın özet adı gösterilmez.
fn picture_label(chosen: Option<&str>, path: &str) -> String {
    match chosen {
        Some(name) => name.to_string(),
        None => Some(file_name(path))
            .filter(|n| !n.starts_with("img-"))
            .unwrap_or_else(|| "Kayıtlı resim".into()),
    }
}

/// Arka plana yeni resim: yakınlık ve konum sıfırlanır.
fn set_image(bg: &mut Background, path: String) {
    bg.image = Some(path);
    bg.zoom = 100;
    bg.offset_x = 0;
    bg.offset_y = 0;
}

fn send_design(sh: &Rc<Shell>, design: String) {
    submit(
        sh,
        PipeRequest::ScreenSend {
            design,
            layer: LAYER,
            force_same: false,
            wear_ok: false,
        },
    );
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

fn color(r: f32, g: f32, b: f32) -> [u8; 3] {
    [r, g, b].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn widget_label(w: &apex_screen::Widget) -> SharedString {
    let name = KINDS.iter().find(|k| k.0 == w.kind).map_or("", |k| k.1);
    match w.kind {
        WidgetKind::Text => format!("{name}: {}", w.text).into(),
        WidgetKind::Image => format!("{name}: {}", file_name(&w.text)).into(),
        _ => name.into(),
    }
}

/// Resim seçtirir; okunamayan dosya kabul edilmez.
fn pick_image(sh: &Shell) -> Option<String> {
    let path = filedlg::pick_image(filedlg::active_window())?;
    check_image(sh, &path).then_some(path)
}

fn check_image(sh: &Shell, path: &str) -> bool {
    // Aynı yoldaki dosya değişmiş olabilir.
    if let Some(r) = sh.screen.renderer.borrow_mut().as_mut() {
        r.clear_cache();
    }
    match apex_screen::load_image(Path::new(path)) {
        Ok(_) => true,
        Err(e) => {
            sh.info(e, true);
            false
        }
    }
}

fn set_background(sh: &Shell, path: String) {
    sh.screen.picture_name.borrow_mut().take();
    edit(sh, |st| {
        st.edit_design(|d| set_image(&mut d.background, path))
    });
}

fn choose_gif(sh: &Shell, path: String) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    let frames = match apex_screen::load_gif(Path::new(&path), fit_of(g.get_picture_fit())) {
        Ok(frames) => frames.len(),
        Err(e) => {
            sh.info(e, true);
            return;
        }
    };
    // Önizleme: ilk kare.
    let preview = apex_screen::load_image(Path::new(&path)).map(|img| {
        Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            img.as_raw(),
            img.width(),
            img.height(),
        ))
    });
    g.set_gif_preview(preview.unwrap_or_default());
    g.set_gif_info(format!("{} · {frames} kare", file_name(&path)).into());
    g.set_gif_chosen(true);
    g.set_show_gif(true);
    *sh.screen.gif.borrow_mut() = Some(path);
}

/// Sade akış: GIF ise GIF gönderimine, resimse parçacıksız "Resim" tasarımının arka planına.
fn choose_media(sh: &Shell, path: String) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    cancel_confirm(sh);
    g.set_result("".into());
    let gif = Path::new(&path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    if gif {
        choose_gif(sh, path);
    } else if check_image(sh, &path) {
        g.set_show_gif(false);
        let fit = fit_of(g.get_picture_fit());
        *sh.screen.picture_name.borrow_mut() = Some(file_name(&path));
        edit(sh, |st| {
            st.picture_design();
            st.edit_design(|d| {
                set_image(&mut d.background, path);
                d.background.fit = fit;
            });
        });
    }
}

/// Pencereye bırakılan dosya: Resim görünümünde ya da GIF ise sade akışa; Canlı panoda resim,
/// seçili resim parçacığına ya da arka plana.
fn drop_file(sh: &Shell, path: &Path) {
    let Some(win) = sh.win.upgrade() else {
        return;
    };
    let g = win.global::<ScreenState>();
    if win.get_current_page() != PAGE || !g.get_ready() {
        return;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let path = path.to_string_lossy().into_owned();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif") {
        sh.info("Yalnızca png, jpg ve gif dosyaları kullanılabilir.", true);
    } else if ext == "gif" || g.get_view() == 0 {
        g.set_view(0);
        choose_media(sh, path);
    } else if sh.state.borrow().design().is_none() {
        sh.info("Önce bir tasarım oluşturun.", true);
    } else if check_image(sh, &path) {
        let on_widget = sh
            .state
            .borrow()
            .widget()
            .is_some_and(|(_, w)| w.kind == WidgetKind::Image);
        if on_widget {
            edit(sh, |st| st.edit_widget(|w| w.text = path));
        } else {
            set_background(sh, path);
        }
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
}

fn set_confirm(sh: &Shell, text: &str) {
    if let Some(w) = sh.win.upgrade() {
        w.global::<ScreenState>().set_confirm_text(text.into());
    }
}

fn cancel_confirm(sh: &Shell) {
    sh.screen.confirm.borrow_mut().take();
    set_confirm(sh, "");
}

fn set_busy(sh: &Shell, busy: bool, percent: u8) {
    sh.screen.busy.set(busy);
    if let Some(w) = sh.win.upgrade() {
        let g = w.global::<ScreenState>();
        g.set_busy(busy);
        g.set_progress(f32::from(percent.min(100)) / 100.0);
    }
}

/// Kaydedilmemiş ekran değişikliği varsa önce kaydeder (arka plan tasarımı config'ten okur).
fn submit(sh: &Rc<Shell>, req: PipeRequest) {
    if sh.screen.sending.replace(true) {
        return;
    }
    cancel_confirm(sh);
    set_busy(sh, true, 0);
    if let Some(w) = sh.win.upgrade() {
        let g = w.global::<ScreenState>();
        g.set_erasing(req == PipeRequest::ScreenErase);
        g.set_error("".into());
        g.set_result("".into());
    }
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
                    format!("Bugün {n} kez yazıldı; bellek yıpranıyor. Yine de gönderilsin mi?"),
                ),
                None => {
                    set_busy(sh, false, 0);
                    set_result(sh, &format!("Gönderilemedi: {e}"), true);
                }
            },
            Ok(d) if d["unchanged"] == true => ask(
                force_same(req),
                format!(
                    "Bu içerik zaten gönderilmişti, yazılmadı (bugün {} yazma). Yine de \
                     gönderilsin mi?",
                    sh.screen.writes_today.get()
                ),
            ),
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
        .is_some_and(|w| w.get_current_page() == PAGE);
    if !visible || !sh.background_running.get() || sh.screen.polling.replace(true) {
        return;
    }
    sh.request(PipeRequest::ScreenStatus, |sh, res| {
        sh.screen.polling.set(false);
        let status = Shell::ok_data(res)
            .ok()
            .and_then(|d| serde_json::from_value::<ScreenStatus>(d).ok());
        if let Some(status) = status {
            apply_status(sh, status);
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
        return;
    }
    let finished = sh.screen.busy.get() && !st.busy;
    let erased = g.get_erasing();
    set_busy(sh, st.busy, st.progress);
    g.set_erasing(st.erasing);
    if finished && st.error.is_none() {
        let done = if erased {
            "Ekran temizlendi."
        } else {
            "Yükleme tamamlandı."
        };
        set_result(sh, done, false);
    }
    g.set_error(st.error.or(st.warning).unwrap_or_default().into());
}

fn write_info(st: &ScreenStatus) -> String {
    let mut text = format!(
        "Ekran içeriği kalıcı belleğe yazılır; ömrü korumak için güncellemeler sınırlıdır: bugün \
         {}/{} otomatik. Elle gönderimlerle bugün {} (50'yi aşınca her gönderimde onay sorulur), \
         toplam {}.",
        st.auto_today, st.daily_cap, st.writes_today, st.writes_total
    );
    if let Some(s) = st.next_auto_s.filter(|&s| s > 0) {
        text.push_str(&format!(
            " Sonraki otomatik yazma en erken {} dk sonra.",
            s.div_ceil(60)
        ));
    }
    text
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
                    format!("Katman {}", i + 1).into()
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
    fn fit_choice_maps_both_ways() {
        assert_eq!(fit_of(0), Fit::Cover);
        assert_eq!(fit_of(1), Fit::Contain);
        assert_eq!(choice_of(Fit::Contain), 1);
        assert_eq!(choice_of(Fit::Cover), 0);
    }

    #[test]
    fn picture_label_hides_copy_names() {
        assert_eq!(picture_label(Some("a.png"), "x/img-1.png"), "a.png");
        assert_eq!(picture_label(None, "x/img-1.png"), "Kayıtlı resim");
        assert_eq!(picture_label(None, "x/kedi.png"), "kedi.png");
    }
}
