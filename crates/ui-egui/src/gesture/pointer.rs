use super::Button;
use craft_keymap::{Key, Mods, Platform};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pointer {
    pub(crate) button: Button,
    pub(crate) mods: Mods,
    pub(crate) key: Option<Key>,
}

pub(crate) fn fits(mods: Mods, inputs: usize) -> bool {
    const MAX_INPUTS: usize = 3;
    inputs + [mods.cmd, mods.ctrl, mods.alt, mods.shift].into_iter().filter(|on| *on).count() <= MAX_INPUTS
}

impl Pointer {
    pub(crate) fn plain(button: Button) -> Self {
        Self { button, mods: Mods::NONE, key: None }
    }

    pub(crate) fn matches(self, input: Self, platform: Platform) -> bool {
        self.button == input.button && self.key == input.key && self.mods.effective(platform) == input.mods
    }

    pub(crate) fn display(self, platform: Platform) -> String {
        let mut parts = self.mods.spoken(platform);
        if let Some(key) = self.key {
            parts.push(key.to_egui().name());
        }
        parts.push(crate::i18n::tr(match self.button {
            Button::Left => "LMB",
            Button::Right => "RMB",
            Button::Middle => "MMB",
            Button::Scroll => "Two-finger scroll",
            Button::Pinch => "Pinch",
        }));
        parts.join("+")
    }
}
