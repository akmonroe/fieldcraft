//! Touch pointer fixes for Android / egui-winit: defer [`egui::Event::PointerGone`] when it arrives
//! in the same frame as a primary release so widgets still see hover at click time (#fieldcraft-android).

use egui::{Event, PointerButton, RawInput, TouchPhase};

use crate::input_sources::Pointers;

/// If the previous frame deferred [`Event::PointerGone`], inject it before this frame's events.
/// When this frame ends a touch or primary press, defer [`Event::PointerGone`] to the next frame.
pub fn defer_pointer_gone_in_hook(pointers: &mut Pointers, raw: &mut RawInput) {
    if pointers.deferred_pointer_gone {
        raw.events.insert(0, Event::PointerGone);
        pointers.deferred_pointer_gone = false;
    }
    let has_release = raw.events.iter().any(|e| {
        matches!(
            e,
            Event::PointerButton {
                button: PointerButton::Primary,
                pressed: false,
                ..
            } | Event::Touch {
                phase: TouchPhase::End,
                ..
            }
        )
    });
    if !has_release {
        return;
    }
    let mut removed = false;
    raw.events.retain(|e| {
        if matches!(e, Event::PointerGone) && !removed {
            removed = true;
            pointers.deferred_pointer_gone = true;
            false
        } else {
            true
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, pos2};

    #[test]
    fn release_and_pointer_gone_same_frame_defer_gone_to_next_frame() {
        let mut pointers = Pointers::default();
        let at = pos2(10.0, 20.0);
        let mut release = RawInput {
            events: vec![
                Event::Touch {
                    device_id: egui::TouchDeviceId(0),
                    id: egui::TouchId(1),
                    phase: TouchPhase::End,
                    pos: at,
                    force: None,
                },
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
                Event::PointerGone,
            ],
            ..Default::default()
        };
        defer_pointer_gone_in_hook(&mut pointers, &mut release);
        assert!(!release.events.iter().any(|e| matches!(e, Event::PointerGone)));
        assert!(pointers.deferred_pointer_gone);

        let mut next = RawInput::default();
        defer_pointer_gone_in_hook(&mut pointers, &mut next);
        assert_eq!(next.events.len(), 1);
        assert!(matches!(next.events[0], Event::PointerGone));
        assert!(!pointers.deferred_pointer_gone);
    }
}