//! Pointer metadata from Android window events. egui-winit already builds egui events; this stub
//! keeps the shell API until FieldCraft ports SolidCraft's `input_sources` stream.

use winit::event::WindowEvent;

pub struct Pointers;

impl Default for Pointers {
    fn default() -> Self {
        Self
    }
}

impl Pointers {
    pub fn note(&mut self, _event: &WindowEvent, _pixels_per_point: f32) {}

    pub fn take(&mut self) {}
}