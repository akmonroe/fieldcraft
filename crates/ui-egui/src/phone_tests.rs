//! Phone chrome and modal touch: edge controls must not sit above kit windows.

use fieldcraft_engine::Session;
use crate::input_sources::{PointerEvent, PointerFrame, Phase, Source};
use solidcraft_ui_registry as registry;

use super::*;
use crate::files::{PrefsStore, Services};
use crate::settings::PAGES;
use solidcraft_ui_kit::prefs_window::Page;

const PORTRAIT: egui::Vec2 = egui::vec2(400.0, 800.0);
/// Typical phone portrait in dp (Pixel-class devices QA uses).
const DEVICE_PORTRAIT: egui::Vec2 = egui::vec2(480.0, 1040.0);
const LANDSCAPE: egui::Vec2 = egui::vec2(800.0, 400.0);
const DEVICE_UI_SCALE: f32 = 1.15;
const STATUS_TOP: f32 = 28.0;

fn app() -> ModelApp {
    let dir = std::env::temp_dir().join(format!("fieldcraft-phone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    ModelApp::new(Session::default()).with_services(Services {
        prefs: Some(PrefsStore::file(dir.join("prefs.json"))),
        ..Default::default()
    })
}

fn phone_raw(screen: egui::Vec2, events: Vec<egui::Event>) -> egui::RawInput {
    phone_raw_at(screen, events, None)
}

fn phone_raw_at(screen: egui::Vec2, events: Vec<egui::Event>, time: Option<f64>) -> egui::RawInput {
    let safe = egui::SafeAreaInsets(egui::epaint::MarginF32 {
        left: 0.0,
        right: 0.0,
        top: STATUS_TOP,
        bottom: 0.0,
    });
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        safe_area_insets: Some(safe),
        focused: true,
        time,
        events,
        ..Default::default()
    }
}

fn phone_frame(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, events: Vec<egui::Event>) {
    if !app.phone.on {
        set_phone_layout(app, true, false);
    }
    let mut raw = phone_raw(screen, events);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

/// FieldCraft Android `raw_input_hook` before egui runs the frame (pointer frame + touch events).
fn android_shell_frame(
    app: &mut ModelApp,
    ctx: &egui::Context,
    screen: egui::Vec2,
    pointer: PointerFrame,
    events: Vec<egui::Event>,
    time: Option<f64>,
) {
    if !app.phone.on {
        set_phone_layout(app, true, false);
    }
    let mut raw = phone_raw_at(screen, events, time);
    solidcraft_ui_kit::window_chrome::collapse_pointer_motion(ctx, &mut raw);
    let pen_touches = app.pointers.pen_touch_ids(&pointer, &raw.events);
    let marked = crate::settings::take_settings_stale_press_clear(app);
    if marked {
        solidcraft_ui_kit::window_chrome::mark_input_stale(ctx);
    }
    // Match `Shell::raw_input_hook`: compose is flushed only for stale recovery, not every press.
    crate::input_trace::apply_android_touch_options(ctx);
    crate::input_trace::hook_before(app, ctx, &raw, pointer.events.len(), pen_touches.len(), marked);
    solidcraft_ui_kit::window_chrome::release_stale_input_with_tracked_buttons_and_pen_touches(ctx, &mut raw, &pen_touches);
    app.raw_input_hook_with_pointers(ctx, &mut raw, pointer);
    crate::input_trace::hook_after(app, ctx, &raw);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

fn android_phone_frame(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, events: Vec<egui::Event>) {
    android_shell_frame(app, ctx, screen, PointerFrame::default(), events, None);
}

fn enable_phone(app: &mut ModelApp) {
    set_phone_layout(app, true, false);
}

fn android_input_options(ctx: &egui::Context) {
    crate::input_trace::apply_android_touch_options(ctx);
}

fn device_phone_layout(app: &mut ModelApp, ctx: &egui::Context) {
    let mut appearance = app.appearance.clone();
    appearance.ui_scale = DEVICE_UI_SCALE;
    app.keep_appearance(appearance);
    app.put_appearance_in_effect(ctx);
}

fn settle(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, n: usize) {
    for _ in 0..n {
        phone_frame(app, ctx, screen, Vec::new());
    }
}

fn android_settle(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, n: usize) {
    for _ in 0..n {
        android_phone_frame(app, ctx, screen, Vec::new());
    }
}

fn page_handle(index: usize) -> &'static str {
    match &PAGES[index] {
        Page::Host(page) => page.handle,
        _ => panic!("only host pages in PAGES"),
    }
}

fn touch_egui_events(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    if pressed {
        vec![
            egui::Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: egui::TouchId(1),
                phase: egui::TouchPhase::Start,
                pos: at,
                force: None,
            },
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    } else {
        vec![
            egui::Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: egui::TouchId(1),
                phase: egui::TouchPhase::End,
                pos: at,
                force: None,
            },
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerGone,
        ]
    }
}

fn touch_pointer_frame(at: egui::Pos2, down: bool) -> PointerFrame {
    let phase = if down { Phase::Down } else { Phase::Up };
    let mut event = PointerEvent::new(Source::Touch, 1, phase, at, 0.0);
    event.is_primary = true;
    event.buttons = u16::from(down);
    event.button = Some(0);
    let mut frame = PointerFrame::default();
    frame.push(event);
    frame
}

/// Touch tap through the Android shell input path (separate down/up frames, pointer metadata).
fn android_touch_tap(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    android_touch_tap_at(app, ctx, screen, at, None, None);
}

fn android_touch_tap_at(
    app: &mut ModelApp,
    ctx: &egui::Context,
    screen: egui::Vec2,
    at: egui::Pos2,
    press_time: Option<f64>,
    release_time: Option<f64>,
) {
    android_shell_frame(
        app,
        ctx,
        screen,
        touch_pointer_frame(at, true),
        touch_egui_events(at, true),
        press_time,
    );
    android_shell_frame(
        app,
        ctx,
        screen,
        touch_pointer_frame(at, false),
        touch_egui_events(at, false),
        release_time,
    );
}

/// Like `adb shell input tap` / short touchscreen presses: down and up in one egui frame.
fn android_adb_tap_same_frame(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    let mut pointer = touch_pointer_frame(at, true);
    pointer.events.push(touch_pointer_frame(at, false).events[0].clone());
    let mut events = touch_egui_events(at, true);
    events.extend(touch_egui_events(at, false));
    android_shell_frame(app, ctx, screen, pointer, events, None);
}

/// Like a real Android frame: Touch plus mirrored primary pointer events (egui-winit).
fn touch_tap_at(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    android_touch_tap(app, ctx, screen, at);
}

fn click_at(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    let press = |pressed| {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    };
    phone_frame(app, ctx, screen, vec![press(true), press(false)]);
}

#[test]
fn chrome_blocked_closes_the_drawer_and_settings_buttons_work() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    open(&mut app, Drawer::Browser);
    settle(&mut app, &ctx, PORTRAIT, 4);
    assert!(app.phone.open.is_some());
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 3);
    assert!(app.phone.open.is_none(), "modals close the drawer");
    assert!(chrome_blocked(&app));
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel is drawn");
    click_at(&mut app, &ctx, PORTRAIT, cancel.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "Cancel closes Settings in portrait with phone chrome");
}

#[test]
fn drawer_scrim_tap_closes() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    open(&mut app, Drawer::Browser);
    settle(&mut app, &ctx, PORTRAIT, 5);
    let frame = app.phone.frame.expect("frame");
    let outside = egui::pos2(frame.domain.right() - 8.0, frame.domain.center().y);
    click_at(&mut app, &ctx, PORTRAIT, outside);
    settle(&mut app, &ctx, PORTRAIT, 4);
    assert!(app.phone.open.is_none(), "scrim tap closes the drawer");
}

#[test]
fn settings_survives_portrait_landscape_portrait() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 3);
    let cancel_center = || registry::rect_of("prefs:cancel").expect("Cancel").center();
    click_at(&mut app, &ctx, PORTRAIT, cancel_center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "portrait Cancel");

    app.open_settings();
    settle(&mut app, &ctx, LANDSCAPE, 3);
    click_at(&mut app, &ctx, LANDSCAPE, cancel_center());
    settle(&mut app, &ctx, LANDSCAPE, 2);
    assert!(!app.settings.open, "landscape Cancel");

    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 3);
    click_at(&mut app, &ctx, PORTRAIT, cancel_center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "portrait again");
}

#[test]
fn settings_cancel_works_with_touch_events() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 4);
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel is drawn");
    touch_tap_at(&mut app, &ctx, PORTRAIT, cancel.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "touch path closes Settings");
}

#[test]
fn settings_cancel_after_stale_primary_press() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    settle(&mut app, &ctx, PORTRAIT, 3);
    let view = app.phone.frame.expect("frame").view;
    let press = egui::Event::PointerButton {
        pos: view.center(),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    android_phone_frame(&mut app, &ctx, PORTRAIT, vec![egui::Event::PointerMoved(view.center()), press]);
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 3);
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel is drawn");
    android_touch_tap(&mut app, &ctx, PORTRAIT, cancel.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "stale viewport press must not block Settings taps");
}

#[test]
fn settings_appearance_cancel_after_stale_primary_press() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    settle(&mut app, &ctx, PORTRAIT, 3);
    let view = app.phone.frame.expect("frame").view;
    let press = egui::Event::PointerButton {
        pos: view.center(),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    android_phone_frame(&mut app, &ctx, PORTRAIT, vec![egui::Event::PointerMoved(view.center()), press]);
    app.settings.section = 1;
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 6);
    // Theme browser may request_repaint every frame while a stale press is held (carousel path).
    for _ in 0..40 {
        android_phone_frame(&mut app, &ctx, PORTRAIT, Vec::new());
    }
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel is drawn on Appearance");
    android_touch_tap(&mut app, &ctx, PORTRAIT, cancel.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "Appearance Cancel after stale viewport press");
}

#[test]
fn settings_appearance_sidebar_after_stale_primary_press() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    settle(&mut app, &ctx, PORTRAIT, 3);
    let view = app.phone.frame.expect("frame").view;
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerMoved(view.center()),
            egui::Event::PointerButton {
                pos: view.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    app.settings.section = 1;
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 6);
    let general = registry::rect_of("prefs:page:General").expect("General sidebar row");
    android_touch_tap(&mut app, &ctx, PORTRAIT, general.center());
    settle(&mut app, &ctx, PORTRAIT, 3);
    assert_eq!(app.settings.section, 0, "Appearance sidebar General after stale press");
}

#[test]
fn settings_ok_and_close_after_stale_viewport_press() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    settle(&mut app, &ctx, PORTRAIT, 3);
    let view = app.phone.frame.expect("frame").view;
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerMoved(view.center()),
            egui::Event::PointerButton {
                pos: view.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 4);
    let ok = registry::rect_of("prefs:ok").expect("OK");
    android_touch_tap(&mut app, &ctx, PORTRAIT, ok.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "OK closes Settings after stale viewport press");

    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 4);
    let close = registry::rect_of("dialog:close").expect("titlebar close");
    android_touch_tap(&mut app, &ctx, PORTRAIT, close.center());
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "× closes Settings after stale viewport press");
}

#[test]
fn settings_modal_scrim_tap_cancels() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 4);
    let window = registry::rect_of("prefs:window").expect("Settings window");
    let below = egui::pos2(window.center().x, (window.bottom() + 24.0).min(PORTRAIT.y - 8.0));
    click_at(&mut app, &ctx, PORTRAIT, below);
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "modal scrim tap should Cancel");
}

#[test]
fn phone_workflow_bar_after_portrait_landscape_portrait() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    android_settle(&mut app, &ctx, PORTRAIT, 4);
    assert!(app.phone.frame.is_some_and(|f| f.bar.is_positive()), "portrait workflow bar");
    android_settle(&mut app, &ctx, LANDSCAPE, 4);
    android_settle(&mut app, &ctx, PORTRAIT, 4);
    assert!(app.phone.frame.is_some_and(|f| f.bar.is_positive()), "workflow bar after rotation");
}

#[test]
fn settings_modal_adb_tap_same_frame_closes() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 8);
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
    android_adb_tap_same_frame(&mut app, &ctx, PORTRAIT, cancel.center());
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "same-frame DOWN+UP should activate Cancel");
}

#[test]
fn settings_modal_taps_on_every_page() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    let n = PAGES.len();
    for i in 0..n {
        app.settings.section = i;
        app.open_settings();
        android_settle(&mut app, &ctx, PORTRAIT, 8);
        let ok = registry::rect_of("prefs:ok").expect("OK on page {i}");
        android_touch_tap(&mut app, &ctx, PORTRAIT, ok.center());
        android_settle(&mut app, &ctx, PORTRAIT, 2);
        assert!(!app.settings.open, "OK should close Settings on page {i} ({})", page_handle(i));

        app.settings.section = i;
        app.open_settings();
        android_settle(&mut app, &ctx, PORTRAIT, 8);
        let close = registry::rect_of("dialog:close").expect("× on page {i}");
        android_touch_tap(&mut app, &ctx, PORTRAIT, close.center());
        android_settle(&mut app, &ctx, PORTRAIT, 2);
        assert!(!app.settings.open, "× should close Settings on page {i}");

        if n > 1 {
            app.settings.section = i;
            app.open_settings();
            android_settle(&mut app, &ctx, PORTRAIT, 8);
            let other = (i + 1) % n;
            let row = registry::rect_of(page_handle(other)).expect("sidebar row");
            android_touch_tap(&mut app, &ctx, PORTRAIT, row.center());
            android_settle(&mut app, &ctx, PORTRAIT, 3);
            assert_eq!(app.settings.section, other, "sidebar from page {i}");
            let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
            android_touch_tap(&mut app, &ctx, PORTRAIT, cancel.center());
            android_settle(&mut app, &ctx, PORTRAIT, 2);
            assert!(!app.settings.open);
        }
    }
}

#[test]
fn settings_modal_release_pointer_gone_same_frame_clicks() {
    let ctx = egui::Context::default();
    android_input_options(&ctx);
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
  android_touch_tap(&mut app, &ctx, PORTRAIT, cancel.center());
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "Cancel with Touch End + release + PointerGone in one frame");

    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    let ok = registry::rect_of("prefs:ok").expect("OK");
    android_touch_tap(&mut app, &ctx, PORTRAIT, ok.center());
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "OK");

    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    let close = registry::rect_of("dialog:close").expect("×");
    android_touch_tap(&mut app, &ctx, PORTRAIT, close.center());
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "×");

    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    let other = registry::rect_of(page_handle(1)).expect("sidebar");
    android_touch_tap(&mut app, &ctx, PORTRAIT, other.center());
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert_eq!(app.settings.section, 1, "sidebar");
}

#[test]
fn settings_modal_footer_within_device_portrait_all_pages() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    device_phone_layout(&mut app, &ctx);
    let screen = DEVICE_PORTRAIT;
    let max_y = screen.y;
    let max_x = screen.x;
    for i in 0..PAGES.len() {
        app.settings.section = i;
        app.open_settings();
        android_settle(&mut app, &ctx, screen, 10);
        let cancel = registry::rect_of("prefs:cancel").expect("Cancel on page {i}");
        assert!(
            cancel.min.x >= 0.0 && cancel.max.x <= max_x && cancel.min.y >= 0.0 && cancel.max.y <= max_y,
            "page {i} ({}) footer {:?} must fit in {max_x}x{max_y}",
            page_handle(i),
            cancel
        );
        let close = registry::rect_of("dialog:close").expect("× on page {i}");
        assert!(close.max.y <= max_y && close.min.y >= 0.0, "titlebar on page {i}");
        app.settings.open = false;
    }
}

#[test]
fn view_compass_home_after_viewport_orbit() {
    use fieldcraft_render::{Camera, StandardView};
    fn is_iso(cam: &Camera) -> bool {
        let (yaw, pitch) = StandardView::Iso.angles();
        (cam.yaw - yaw).abs() < 1e-6 && (cam.pitch - pitch).abs() < 1e-6
    }
    let ctx = egui::Context::default();
    android_input_options(&ctx);
    let mut app = app();
    enable_phone(&mut app);
    let corners = [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0], [0, 0, 10], [10, 0, 10], [10, 10, 10], [0, 10, 10]];
    app.run("mesh.block", serde_json::json!({"body": "Bar", "kind": "hex8", "corners": corners, "divisions": [2, 2, 2]}))
        .unwrap();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    app.fit_view();
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    let view = app.phone.frame.expect("frame").view;
    let from = view.center();
    let to = from + egui::vec2(90.0, 50.0);
    android_shell_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        touch_pointer_frame(from, true),
        vec![egui::Event::PointerMoved(from), egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
        None,
    );
    android_shell_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        PointerFrame::default(),
        vec![egui::Event::PointerMoved(to)],
        None,
    );
    android_shell_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        touch_pointer_frame(to, false),
        vec![
            egui::Event::PointerMoved(to),
            egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ],
        None,
    );
    assert!(!is_iso(&app.cam), "orbit should leave a non-iso view");
    let home = registry::rect_of("axis_view:home").expect("view cube home");
    android_touch_tap(&mut app, &ctx, PORTRAIT, home.center());
    android_settle(&mut app, &ctx, PORTRAIT, 3);
    assert!(is_iso(&app.cam), "home chip should restore iso after viewport orbit");
}

#[test]
fn settings_gear_open_device_layout_cancel_after_850ms() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    device_phone_layout(&mut app, &ctx);
    android_settle(&mut app, &ctx, DEVICE_PORTRAIT, 4);
    assert!(app.phone.active());
    let gear = registry::rect_of("app_bar:settings").expect("gear in app bar");
    android_touch_tap(&mut app, &ctx, DEVICE_PORTRAIT, gear.center());
    android_settle(&mut app, &ctx, DEVICE_PORTRAIT, 8);
    assert!(app.settings.open, "gear opens Settings on device layout");
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
    let t0 = 10_000.0;
    android_touch_tap_at(&mut app, &ctx, DEVICE_PORTRAIT, cancel.center(), Some(t0), Some(t0 + 0.85));
    android_settle(&mut app, &ctx, DEVICE_PORTRAIT, 2);
    assert!(!app.settings.open, "850 ms Cancel on device-sized modal (Android touch options every frame)");
}

#[test]
fn settings_cancel_after_850ms_press_counts_as_click() {
    let ctx = egui::Context::default();
    android_input_options(&ctx);
    let mut app = app();
    enable_phone(&mut app);
    app.open_settings();
    android_settle(&mut app, &ctx, PORTRAIT, 6);
    let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
    let t0 = 5_000.0;
    android_touch_tap_at(&mut app, &ctx, PORTRAIT, cancel.center(), Some(t0), Some(t0 + 0.85));
    android_settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "850 ms press must still click Cancel with extended max_click_duration");
}

#[test]
fn report_respects_the_status_bar_inset() {
    let ctx = egui::Context::default();
    let mut app = app();
    enable_phone(&mut app);
    app.report_bug(None);
    settle(&mut app, &ctx, PORTRAIT, 4);
    assert!(
        ctx.content_rect().top() >= STATUS_TOP - 1.0,
        "safe-area insets should shrink the content below the status bar (got top {})",
        ctx.content_rect().top()
    );
}