//! Opt-in Android / modal pointer tracing (`fieldcraft::input` log target).
//!
//! On Android QA builds tracing is always on while Settings is open (logged at **info** so the
//! default `Info` log cap still shows it). On desktop, set `FIELDCRAFT_INPUT_TRACE=1` or
//! `FIELDCRAFT_ANDROID_INPUT_DEBUG=1` (legacy) for **debug** lines.
//!
//! Logcat tag is `FieldCraft`; filter with:
//! `adb logcat -s FieldCraft | rg fieldcraft::input`

use egui::{Context, Event, LayerId, Pos2, RawInput};

use crate::ModelApp;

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
pub fn after_ui(app: &ModelApp, ctx: &Context) {
    if !enabled() || !app.settings.open {
        return;
    }
    let ok = solidcraft_ui_registry::rect_of("prefs:ok");
    let cancel = solidcraft_ui_registry::rect_of("prefs:cancel");
    let (any_down, primary, hover) = ctx.input(|i| (i.pointer.any_down(), i.pointer.primary_down(), i.pointer.hover_pos()));
    let top_modal = ctx.memory(|m| m.top_modal_layer());
    let layer = hover.map(|p| layer_at(ctx, p));
    let (could_click, clicked) = ctx.input(|i| {
        let could = i.pointer.could_any_button_be_click();
        let click = [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle]
            .into_iter()
            .any(|b| i.pointer.button_clicked(b));
        (could, click)
    });
    trace_log!(
        "after_ui: section={} chrome_blocked={} top_modal={top_modal:?} \
         any_down={any_down} primary_down={primary} could_click={could_click} any_clicked={clicked} \
         hover={hover:?} hover_layer={layer:?} ok_rect={ok:?} cancel_rect={cancel:?}",
        app.settings.section,
        crate::phone::chrome_blocked(app)
    );
}