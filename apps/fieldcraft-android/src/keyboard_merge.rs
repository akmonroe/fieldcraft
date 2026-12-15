//! Merge Activity `typed` events into egui `RawInput` without dropping commits the kit typed.
//!
//! winit may also forward `Event::Text` for the same IME commit; strip only those prefix events,
//! not the ones [`craft_android::keyboard::events`] just appended (see SolidCraft Android shell).

use craft_android::keyboard::{self, Typed};
use egui::{Event, Modifiers, RawInput};

/// Append `typed` to `raw` and drop duplicate winit `Event::Text` that preceded this batch.
pub fn merge_typed(raw: &mut RawInput, typed: Typed, modifiers: Modifiers, composing: &mut bool) {
    let before = raw.events.len();
    let added = keyboard::events(typed, modifiers, composing);
    let inserts = added.iter().any(|e| matches!(e, Event::Text(_) | Event::Ime(egui::ImeEvent::Commit(_))));
    raw.events.extend(added);
    if inserts {
        let tail = raw.events.split_off(before);
        raw.events.retain(|e| !matches!(e, Event::Text(_)));
        raw.events.extend(tail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Event;

    #[test]
    fn commit_keeps_keyboard_text_and_strips_only_winit_text_duplicates() {
        let mut composing = false;
        let mut raw = RawInput::default();
        raw.events.push(Event::Text("dup".into()));
        merge_typed(&mut raw, Typed::Commit { text: "abc".into() }, Modifiers::NONE, &mut composing);
        let text: Vec<_> = raw.events.iter().filter_map(|e| match e {
            Event::Text(t) => Some(t.as_str()),
            _ => None,
        }).collect();
        assert_eq!(text, vec!["abc"], "winit duplicate removed, typed commit kept");
    }

    #[test]
    fn compose_does_not_strip_prefix_text() {
        let mut composing = false;
        let mut raw = RawInput::default();
        raw.events.push(Event::Text("keep".into()));
        merge_typed(&mut raw, Typed::Compose { text: "wo".into() }, Modifiers::NONE, &mut composing);
        assert!(raw.events.iter().any(|e| matches!(e, Event::Text(s) if s == "keep")));
        assert!(composing);
    }

    #[test]
    fn compose_text_is_committed_when_flushed_as_commit() {
        let mut composing = false;
        let mut raw = RawInput::default();
        merge_typed(&mut raw, Typed::Compose { text: "abc12".into() }, Modifiers::NONE, &mut composing);
        assert!(composing);
        merge_typed(&mut raw, Typed::Commit { text: "abc12".into() }, Modifiers::NONE, &mut composing);
        assert!(!composing);
        let ime: Vec<_> = raw.events.iter().filter_map(|e| match e {
            Event::Ime(egui::ImeEvent::Commit(s)) => Some(s.as_str()),
            _ => None,
        }).collect();
        assert_eq!(ime, vec!["abc12"]);
    }

    #[test]
    fn ime_commit_after_compose_strips_winit_dup_only() {
        let mut composing = false;
        let mut raw = RawInput::default();
        merge_typed(&mut raw, Typed::Compose { text: "a".into() }, Modifiers::NONE, &mut composing);
        raw.events.push(Event::Text("dup".into()));
        merge_typed(&mut raw, Typed::Commit { text: "word".into() }, Modifiers::NONE, &mut composing);
        let text: Vec<_> = raw.events.iter().filter_map(|e| match e {
            Event::Text(t) => Some(t.clone()),
            _ => None,
        }).collect();
        assert!(!text.iter().any(|t| t == "dup"));
        assert!(raw.events.iter().any(|e| matches!(e, Event::Ime(egui::ImeEvent::Commit(s)) if s == "word")));
    }
}