use crate::gesture::{Button, Pointer};
use craft_keymap::Mods;

/// Keep the physical chord through the release. Graph widgets see a primary button for
/// node operations, including when the user assigned a different physical button.
#[derive(Default)]
pub(crate) struct Press {
    pub input: Option<Pointer>,
    pub view: [Option<Pointer>; 3],
    pub(super) selection: Option<egui::Modifiers>,
    pub(super) restore: Option<egui::Modifiers>,
    pub(super) capture: Option<(Button, bool)>,
}

impl Press {
    /// After the shared pointer runtime snapshots the logical selection modifiers, leave
    /// the physical state intact for egui and the next frame
    pub(crate) fn restore_modifiers(&mut self, ctx: &egui::Context) {
        if let Some(modifiers) = self.restore.take() {
            ctx.input_mut(|input| input.modifiers = modifiers);
        }
    }

    pub(crate) fn graph_input(&self, mods: Mods) -> Pointer {
        self.input.unwrap_or(Pointer { button: Button::Left, key: None, mods })
    }
}
