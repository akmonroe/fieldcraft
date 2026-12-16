//! Opt-in Android / modal pointer tracing (`fieldcraft::input` log target).
//!
//! On Android QA builds tracing is always on while Settings is open (logged at **info** so the
//! default `Info` log cap still shows it). On desktop, set `FIELDCRAFT_INPUT_TRACE=1` or
//! `FIELDCRAFT_ANDROID_INPUT_DEBUG=1` (legacy) for **debug** lines.
//!
//! Logcat tag is `FieldCraft`; filter with:
//! `adb logcat -s FieldCraft | rg fieldcraft::input`
//!
//! On Appearance without page scroll, the theme carousel's horizontal scroller often shows up in
//! traces as a full-window widget (`Sense::click_and_drag`, id short form like `87BA`).

use egui::{Context, Event, LayerId, Pos2, RawInput, WidgetRect};

use crate::ModelApp;

/// Touchscreen press windows on Android (`Shell` and host phone harness).
pub const ANDROID_MAX_CLICK_DURATION: f64 = 2.0;

/// egui defaults to 0.8 s; slow frames and deliberate taps exceed that unless set every session.
pub fn apply_android_touch_options(ctx: &Context) {
    ctx.options_mut(|o| o.input_options.max_click_duration = ANDROID_MAX_CLICK_DURATION);
}

const TARGET: &str = "fieldcraft::input";

/// Log at info on Android (shell caps at Info); debug elsewhere.
macro_rules! trace_log {
    ($($t:tt)*) => {
        if cfg!(target_os = "android") {
            log::info!(target: TARGET, $($t)*);
        } else {
            log::debug!(target: TARGET, $($t)*);
        }
    };
}

pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        // QA Android builds: trace is compiled on so logcat can always filter `fieldcraft::input`.
        cfg!(target_os = "android")
            || std::env::var_os("FIELDCRAFT_INPUT_TRACE").is_some()
            || std::env::var_os("FIELDCRAFT_ANDROID_INPUT_DEBUG").is_some()
    })
}

fn summarize_event(event: &Event) -> String {
    match event {
        Event::Touch { phase, pos, id, .. } => format!("Touch {:?} id={:?} @{pos:?}", phase, id),
        Event::PointerButton { pos, button, pressed, .. } => format!("PointerButton {button:?} pressed={pressed} @{pos:?}"),
        Event::PointerMoved(pos) => format!("PointerMoved @{pos:?}"),
        Event::PointerGone => "PointerGone".into(),
        Event::WindowFocused(f) => format!("WindowFocused({f})"),
        other => format!("{other:?}"),
    }
}

fn layer_at(ctx: &Context, pos: Pos2) -> Option<LayerId> {
    ctx.layer_id_at(pos)
}

pub fn hook_before(app: &ModelApp, ctx: &Context, raw: &RawInput, pointer_events: usize, pen_touches: usize, marked_stale: bool) {
    if !enabled() || !app.settings_open() {
        return;
    }
    let sample: Vec<_> = raw.events.iter().map(summarize_event).collect();
    let (any_down, primary, pos) = ctx.input(|i| {
        (
            i.pointer.any_down(),
            i.pointer.primary_down(),
            i.pointer.interact_pos().or(i.pointer.latest_pos()),
        )
    });
    trace_log!(
        "hook_before: marked_stale={marked_stale} pen_touches={pen_touches} pointer_frame_events={pointer_events} \
         egui_any_down={any_down} primary_down={primary} prior_pos={pos:?} raw_events={sample:?}"
    );
}

pub fn hook_after(app: &ModelApp, ctx: &Context, raw: &RawInput) {
    if !enabled() || !app.settings_open() {
        return;
    }
    let sample: Vec<_> = raw.events.iter().map(summarize_event).collect();
    let (any_down, primary, wants) = ctx.input(|i| (i.pointer.any_down(), i.pointer.primary_down(), i.focused));
    let top_modal = ctx.memory(|m| m.top_modal_layer());
    let chrome = crate::phone::chrome_blocked(app);
    let at = raw.events.iter().find_map(|e| match e {
        Event::PointerButton { pos, .. } | Event::PointerMoved(pos) | Event::Touch { pos, .. } => Some(*pos),
        _ => None,
    });
    let layer = at.map(|p| layer_at(ctx, p));
    trace_log!(
        "hook_after: chrome_blocked={chrome} top_modal={top_modal:?} focused={wants} \
         any_down={any_down} primary_down={primary} layer_at={layer:?} pos={at:?} raw_after={sample:?}"
    );
}

/// Call after Settings drew: pointer state and whether kit regions exist this frame.
fn short_widget(w: &WidgetRect) -> String {
    format!(
        "{} layer={:?} enabled={} sense={:?} rect={:?}",
        w.id.short_debug_format(),
        w.layer_id,
        w.enabled,
        w.sense,
        w.interact_rect
    )
}

fn log_hit_at(ctx: &Context, label: &str, pos: Option<Pos2>) {
    let Some(pos) = pos else {
        trace_log!("widget_hits/{label}: no pos");
        return;
    };
    let hits = ctx.widget_hits_at(pos);
    let click = hits.click.as_ref().map(short_widget);
    let drag = hits.drag.as_ref().map(short_widget);
    let contains: Vec<_> = hits.contains_pointer.iter().take(4).map(short_widget).collect();
    let layer = layer_at(ctx, pos);
    trace_log!(
        "widget_hits/{label}: pos={pos:?} layer_at={layer:?} click={click:?} drag={drag:?} contains_top={contains:?}"
    );
}

fn log_response(ctx: &Context, label: &str, id: egui::Id) {
    let Some(r) = ctx.read_response(id) else {
        trace_log!("response/{label}: id={} no stored response", id.short_debug_format());
        return;
    };
    trace_log!(
        "response/{label}: id={} layer_id={:?} rect={:?} hovered={} contains_pointer={} \
         down_on={} clicked={} enabled={} sense={:?}",
        r.id.short_debug_format(),
        r.layer_id,
        r.rect,
        r.hovered(),
        r.contains_pointer(),
        r.is_pointer_button_down_on(),
        r.clicked(),
        r.enabled(),
        r.sense,
    );
}

fn log_cancel_response(ctx: &Context, handle_rect: &str) {
    let cancel_rect = solidcraft_ui_registry::rect_of("prefs:cancel")
        .or_else(|| solidcraft_ui_registry::rect_of("dialog:cancel"));
    let Some(rect) = cancel_rect else {
        trace_log!("cancel_response: no registry rect for prefs:cancel / dialog:cancel");
        return;
    };
    let center = rect.center();
    let layer_hover = layer_at(ctx, center);
    let hits = ctx.widget_hits_at(center);
    let click_hit = hits.click.as_ref().map(short_widget);
    trace_log!(
        "cancel_registry: handle_rect={handle_rect} rect={rect:?} layer_at_center={layer_hover:?} hit_click={click_hit:?}"
    );
    if let Some(w) = hits.click.as_ref()
        && w.interact_rect.intersects(rect)
    {
        log_response(ctx, "cancel_hit", w.id);
    }
}

pub fn after_ui(app: &ModelApp, ctx: &Context) {
    if !enabled() || !app.settings.open {
        return;
    }
    let ok = solidcraft_ui_registry::rect_of("prefs:ok");
    let cancel = solidcraft_ui_registry::rect_of("prefs:cancel");
    let max_click = ctx.options(|o| o.input_options.max_click_duration);
    let (any_down, primary, hover, time, press_pos, release_click) = ctx.input(|i| {
        let mut press_pos = None;
        let mut release_click = None;
        for event in &i.events {
            if let Event::PointerButton { pos, pressed, .. } = event {
                if *pressed {
                    press_pos = Some(*pos);
                } else {
                    release_click = Some(i.pointer.could_any_button_be_click());
                }
            }
        }
        (
            i.pointer.any_down(),
            i.pointer.primary_down(),
            i.pointer.hover_pos(),
            i.time,
            press_pos,
            release_click,
        )
    });
    let zoom = ctx.zoom_factor();
    let ppp = ctx.pixels_per_point();
    let top_modal = ctx.memory(|m| m.top_modal_layer());
    let layer = hover.map(|p| layer_at(ctx, p));
    let using_pointer = ctx.egui_is_using_pointer();
    let (could_click, clicked) = ctx.input(|i| {
        let could = i.pointer.could_any_button_be_click();
        let click = [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle]
            .into_iter()
            .any(|b| i.pointer.button_clicked(b));
        (could, click)
    });
    let snapshot = ctx.interaction_snapshot(|s| {
        let hovered: Vec<_> = s.hovered.iter().map(|id| id.short_debug_format().to_string()).collect();
        let contains: Vec<_> = s.contains_pointer.iter().take(6).map(|id| id.short_debug_format().to_string()).collect();
        (
            s.clicked.map(|id| id.short_debug_format().to_string()),
            hovered,
            contains,
        )
    });
    trace_log!(
        "after_ui: section={} chrome_blocked={} top_modal={top_modal:?} \
         any_down={any_down} primary_down={primary} could_click={could_click} any_clicked={clicked} \
         max_click_duration={max_click} time={time} zoom={zoom} ppp={ppp} egui_using_pointer={using_pointer} \
         interact_clicked={:?} interact_hovered={:?} interact_contains={:?} \
         release_had_click_event={release_click:?} hover={hover:?} hover_layer={layer:?} \
         ok_rect={ok:?} cancel_rect={cancel:?}",
        app.settings.section,
        crate::phone::chrome_blocked(app),
        snapshot.0,
        snapshot.1,
        snapshot.2,
    );
    if press_pos.is_some() || release_click.is_some() {
        log_hit_at(ctx, "press", press_pos);
        if let Some(hover) = hover {
            log_hit_at(ctx, "hover", Some(hover));
        }
        log_cancel_response(ctx, "after_ui");
    }
}