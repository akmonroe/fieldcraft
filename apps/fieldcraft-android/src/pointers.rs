//! Window pointer events as a [`PointerFrame`] for FieldCraft's Android shell.
//!
//! egui-winit already builds egui events; this records contact metadata for stale-input
//! recovery (`pen_touch_ids`). Crates.io winit does not expose Android tool-type APIs, so
//! touches are recorded as finger contacts (the usual case on phones).

use std::time::Instant;

use egui::Pos2;
use fieldcraft_ui_egui::input_sources::{MAX_CONTACTS, Phase, PointerEvent, PointerFrame, Source, Tilt};
use winit::event::{ElementState, Force, MouseButton, TouchPhase, WindowEvent};

/// The cursor's id in the stream; touches use Android's own ids.
const CURSOR: i64 = -1;

pub struct Pointers {
    frame: PointerFrame,
    start: Instant,
    cursor: Option<Pos2>,
    buttons: u16,
    touches: Vec<u64>,
}

impl Default for Pointers {
    fn default() -> Self {
        Self { frame: PointerFrame::default(), start: Instant::now(), cursor: None, buttons: 0, touches: Vec::new() }
    }
}

fn pressure(force: Force) -> f32 {
    let share = match force {
        Force::Normalized(share) => share,
        Force::Calibrated { force, max_possible_force, .. } if max_possible_force > 0.0 => force / max_possible_force,
        Force::Calibrated { .. } => 0.0,
    };
    share.clamp(0.0, 1.0) as f32
}

fn button_bits(button: MouseButton) -> Option<(u16, u8)> {
    Some(match button {
        MouseButton::Left => (1, 0),
        MouseButton::Right => (2, 2),
        MouseButton::Middle => (4, 1),
        MouseButton::Back => (8, 3),
        MouseButton::Forward => (16, 4),
        MouseButton::Other(_) => return None,
    })
}

fn points(x: f64, y: f64, pixels_per_point: f32) -> Option<Pos2> {
    let pos = egui::pos2(x as f32, y as f32) / pixels_per_point;
    (pixels_per_point.is_finite() && pixels_per_point > 0.0 && pos.is_finite()).then_some(pos)
}

impl Pointers {
    pub fn note(&mut self, event: &WindowEvent, pixels_per_point: f32) {
        let time = self.start.elapsed().as_secs_f64();
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(pos) = points(position.x, position.y, pixels_per_point) else { return };
                self.cursor = Some(pos);
                let mut e = PointerEvent::new(Source::Mouse, CURSOR, Phase::Move, pos, time);
                e.buttons = self.buttons;
                self.frame.push(e);
            }
            WindowEvent::CursorEntered { .. } | WindowEvent::CursorLeft { .. } => {
                let phase = if matches!(event, WindowEvent::CursorEntered { .. }) { Phase::Enter } else { Phase::Leave };
                if let Some(pos) = self.cursor {
                    self.frame.push(PointerEvent { buttons: self.buttons, ..PointerEvent::new(Source::Mouse, CURSOR, phase, pos, time) });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let bits = button_bits(*button);
                let pressed = *state == ElementState::Pressed;
                if let Some((bit, _)) = bits {
                    if pressed {
                        self.buttons |= bit;
                    } else {
                        self.buttons &= !bit;
                    }
                }
                let Some(pos) = self.cursor else { return };
                let phase = if pressed { Phase::Down } else { Phase::Up };
                let e = PointerEvent {
                    buttons: self.buttons,
                    button: bits.map(|(_, n)| n),
                    ..PointerEvent::new(Source::Mouse, CURSOR, phase, pos, time)
                };
                self.frame.push(e);
            }
            WindowEvent::Touch(touch) => {
                let Some(pos) = points(touch.location.x, touch.location.y, pixels_per_point) else { return };
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                if phase == Phase::Down && !self.touches.contains(&touch.id) && self.touches.len() < MAX_CONTACTS {
                    self.touches.push(touch.id);
                }
                let is_primary = self.touches.first() == Some(&touch.id);
                if matches!(phase, Phase::Up | Phase::Cancel) {
                    self.touches.retain(|t| *t != touch.id);
                }
                let id = i64::from_ne_bytes(touch.id.to_ne_bytes());
                let mut e = PointerEvent::new(Source::Touch, id, phase, pos, time);
                e.is_primary = is_primary;
                let down = u16::from(matches!(phase, Phase::Down | Phase::Move));
                e.buttons = down;
                e.button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
                e.sample.pressure = touch.force.map(pressure);
                e.sample.tilt = Tilt::default();
                self.frame.push(e);
            }
            WindowEvent::Focused(false) => {
                self.buttons = 0;
                self.touches.clear();
                self.frame.lost = true;
            }
            _ => {}
        }
    }

    pub fn take(&mut self) -> PointerFrame {
        std::mem::take(&mut self.frame)
    }
}