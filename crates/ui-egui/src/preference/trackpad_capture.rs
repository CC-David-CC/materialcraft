//! ChordRecorder handles buttons per viewport. Pinch and two-finger scrolling also need
//! to be taken before the preferences list handles them, including in immediate windows.

use egui::{Context, Event, MouseWheelSource, Plugin, RawInput, ViewportId};

use super::State;
use super::shortcut_edit::ShortcutEdit;
use crate::gesture::{Button, Gesture, Pointer};

#[derive(Default)]
pub(crate) struct TrackpadCapture {
    waiting: Option<(ViewportId, Button)>,
    recorded: Option<(ViewportId, Button)>,
}

impl TrackpadCapture {
    fn target(ctx: &Context, state: &State) -> Option<(ViewportId, Button)> {
        let (label, _) = state.capturing.as_ref()?;
        let button = if label == Gesture::Pan.label() {
            Button::Scroll
        } else if label == Gesture::Zoom.label() {
            Button::Pinch
        } else {
            return None;
        };
        Some((ctx.viewport_id(), button))
    }

    pub(super) fn listen(ctx: &Context, state: &State) {
        if let Some(input) = ctx.plugin_opt::<Self>() {
            input.lock().waiting = Self::target(ctx, state);
        }
    }

    pub(super) fn take(ctx: &Context, state: &State) -> Option<ShortcutEdit> {
        let target = Self::target(ctx, state)?;
        let recorded = ctx.plugin_opt::<Self>()?.lock().recorded.take()?;
        (recorded == target).then(|| ShortcutEdit::Pointer(Pointer::plain(target.1)))
    }
}

impl Plugin for TrackpadCapture {
    fn debug_name(&self) -> &'static str {
        "Trackpad shortcut capture"
    }

    fn input_hook(&mut self, _: &Context, input: &mut RawInput) {
        // The active context still belongs to the parent during an immediate child's input hook
        let Some(target) = self.waiting.take_if(|(viewport, _)| *viewport == input.viewport_id) else { return };
        self.recorded = None;
        for event in &mut input.events {
            match (target.1, event) {
                (Button::Pinch, Event::Zoom(factor)) => *factor = 1.0,
                (Button::Scroll, Event::MouseWheel { source: MouseWheelSource::Trackpad, delta, .. }) if *delta != egui::Vec2::ZERO => {
                    *delta = egui::Vec2::ZERO
                }
                _ => continue,
            }
            self.recorded = Some(target);
        }
    }
}
