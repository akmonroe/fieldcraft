//! Phone chrome and modal touch: edge controls must not sit above kit windows.

use fieldcraft_engine::Session;
use solidcraft_ui_registry as registry;

use super::*;
use crate::files::{PrefsStore, Services};
use crate::settings::PAGES;
use solidcraft_ui_kit::prefs_window::Page;

const PORTRAIT: egui::Vec2 = egui::vec2(400.0, 800.0);
const LANDSCAPE: egui::Vec2 = egui::vec2(800.0, 400.0);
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

/// Like FieldCraft Android `raw_input_hook` before egui runs the frame.
fn android_phone_frame(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, events: Vec<egui::Event>) {
    if !app.phone.on {
        set_phone_layout(app, true, false);
    }
    let mut raw = phone_raw(screen, events);
    solidcraft_ui_kit::window_chrome::collapse_pointer_motion(ctx, &mut raw);
    if crate::settings::take_settings_stale_press_clear(app) {
        solidcraft_ui_kit::window_chrome::mark_input_stale(ctx);
    }
    solidcraft_ui_kit::window_chrome::release_stale_input(ctx, &mut raw);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

fn enable_phone(app: &mut ModelApp) {
    set_phone_layout(app, true, false);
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

fn android_primary_tap(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    let press = |pressed| {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    };
    android_phone_frame(app, ctx, screen, vec![press(true), press(false)]);
}

/// Like a real Android frame: Touch plus mirrored primary pointer events (egui-winit).
fn touch_tap_at(app: &mut ModelApp, ctx: &egui::Context, screen: egui::Vec2, at: egui::Pos2) {
    let touch = |pressed| {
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
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Touch {
                    device_id: egui::TouchDeviceId(0),
                    id: egui::TouchId(1),
                    phase: egui::TouchPhase::End,
                    pos: at,
                    force: None,
                },
            ]
        }
    };
    phone_frame(app, ctx, screen, touch(true));
    phone_frame(app, ctx, screen, touch(false));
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
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerButton {
                pos: cancel.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: cancel.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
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
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerButton {
                pos: cancel.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: cancel.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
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
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerButton {
                pos: general.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: general.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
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
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerButton {
                pos: ok.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: ok.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    settle(&mut app, &ctx, PORTRAIT, 2);
    assert!(!app.settings.open, "OK closes Settings after stale viewport press");

    app.open_settings();
    settle(&mut app, &ctx, PORTRAIT, 4);
    let close = registry::rect_of("dialog:close").expect("titlebar close");
    android_phone_frame(
        &mut app,
        &ctx,
        PORTRAIT,
        vec![
            egui::Event::PointerButton {
                pos: close.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: close.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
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
        android_primary_tap(&mut app, &ctx, PORTRAIT, ok.center());
        android_settle(&mut app, &ctx, PORTRAIT, 2);
        assert!(!app.settings.open, "OK should close Settings on page {i} ({})", page_handle(i));

        app.settings.section = i;
        app.open_settings();
        android_settle(&mut app, &ctx, PORTRAIT, 8);
        let close = registry::rect_of("dialog:close").expect("× on page {i}");
        android_primary_tap(&mut app, &ctx, PORTRAIT, close.center());
        android_settle(&mut app, &ctx, PORTRAIT, 2);
        assert!(!app.settings.open, "× should close Settings on page {i}");

        if n > 1 {
            app.settings.section = i;
            app.open_settings();
            android_settle(&mut app, &ctx, PORTRAIT, 8);
            let other = (i + 1) % n;
            let row = registry::rect_of(page_handle(other)).expect("sidebar row");
            android_primary_tap(&mut app, &ctx, PORTRAIT, row.center());
            android_settle(&mut app, &ctx, PORTRAIT, 3);
            assert_eq!(app.settings.section, other, "sidebar from page {i}");
            let cancel = registry::rect_of("prefs:cancel").expect("Cancel");
            android_primary_tap(&mut app, &ctx, PORTRAIT, cancel.center());
            android_settle(&mut app, &ctx, PORTRAIT, 2);
            assert!(!app.settings.open);
        }
    }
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