//! Mouse and trackpad bindings. Defaults stay platform independent in the preferences file.

mod button;
mod pointer;

pub(crate) use button::Button;
use craft_keymap::{Mods, Platform};
pub(crate) use pointer::{Pointer, fits};
use serde::{Deserialize, Serialize};

use crate::state::Prefs;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Gesture {
    Pan,
    Zoom,
    Toggle,
    MoveLink,
    Subtract,
    FreeMove,
    FrameOnly,
    Branch,
    Disconnect,
    Dot,
    Preview,
    Orbit,
    Environment,
    LightOrbit,
    LightDistance,
    SelectMesh,
}

use Gesture::*;

impl Gesture {
    pub(crate) const NAVIGATION: [Self; 2] = [Pan, Zoom];
    pub(crate) const GRAPH: &[Self] = &[Toggle, MoveLink, Subtract, FreeMove, FrameOnly, Branch, Disconnect, Dot, Preview];

    pub(crate) const GROUPS: [(&'static str, &'static [Self]); 3] =
        [("Navigation", &Self::NAVIGATION), ("Graph", Self::GRAPH), ("3D View", &[Orbit, Environment, LightOrbit, LightDistance, SelectMesh])];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Pan => "Pan",
            Zoom => "Zoom at the pointer",
            Toggle => "Toggle a node or extend a box selection",
            MoveLink => "Move a link from an input",
            Subtract => "Subtract from a box selection",
            FreeMove => "Move without snapping",
            FrameOnly => "Move just the frame",
            Branch => "Branch a link from an input",
            Disconnect => "Disconnect a port",
            Dot => "Insert a dot on a link",
            Preview => "Preview a node in 2D",
            Orbit => "Orbit the camera",
            Environment => "Turn the environment",
            LightOrbit => "Orbit the first light",
            LightDistance => "Move the active light closer or farther",
            SelectMesh => "Select mesh",
        }
    }

    fn default_button(self) -> Button {
        match self {
            Pan | Zoom | Environment | LightDistance => Button::Right,
            _ => Button::Left,
        }
    }

    pub(crate) fn default_mods(self) -> Mods {
        match self {
            Orbit => Mods::NONE,
            Pan | FreeMove | Branch | Toggle => Mods::CMD,
            Zoom | FrameOnly | Disconnect | Dot | Preview => Mods::ALT,
            MoveLink | Subtract | LightOrbit | LightDistance | SelectMesh => Mods::SHIFT,
            Environment => Mods { shift: true, ..Mods::CTRL },
        }
    }

    pub(crate) fn bindings(self, prefs: &Prefs) -> std::borrow::Cow<'_, [Pointer]> {
        if let Some(saved) = prefs.gestures.get(&self) {
            return std::borrow::Cow::Borrowed(saved);
        }
        let mut keys = vec![Pointer { mods: self.default_mods(), button: self.default_button(), key: None }];
        match self {
            Pan => keys.extend([Pointer::plain(Button::Middle), Pointer::plain(Button::Scroll)]),
            Zoom => keys.push(Pointer::plain(Button::Pinch)),
            _ => {}
        }
        std::borrow::Cow::Owned(keys)
    }

    pub(crate) fn matches(self, prefs: &Prefs, platform: Platform, input: Pointer) -> bool {
        if let Some(saved) = prefs.gestures.get(&self) {
            return saved.iter().any(|binding| binding.matches(input, platform));
        }
        input.key.is_none()
            && ((input.button == self.default_button() && input.mods == self.default_mods().effective(platform))
                || self == Pan && matches!(input.button, Button::Middle | Button::Scroll) && input.mods.is_none()
                || self == Zoom && input.button == Button::Pinch && input.mods.is_none())
    }

    // A single combination can act differently on a node, a frame, a port or a wire
    fn competes(self, other: Self) -> bool {
        if self == other {
            return false;
        }
        Self::NAVIGATION.contains(&self)
            || Self::NAVIGATION.contains(&other)
            || [[Orbit, LightOrbit, Environment, LightDistance].as_slice(), &[Branch, MoveLink], &[Toggle, Subtract]]
                .iter()
                .any(|group| group.contains(&self) && group.contains(&other))
    }

    fn all() -> impl Iterator<Item = Self> {
        Self::GROUPS.into_iter().flat_map(|(_, group)| group.iter().copied())
    }

    /// A draft edit can collide with a gesture assigned after Preferences opened.
    /// Check only inputs introduced by the two independent edits, including restored defaults.
    pub(crate) fn merge_conflict(base: &Prefs, draft: &Prefs, merged: &Prefs, platform: Platform) -> Option<(Self, Pointer)> {
        for action in Self::all().filter(|action| draft.gestures.get(action) != base.gestures.get(action)) {
            for &binding in action.bindings(merged).iter() {
                let input = Pointer { mods: binding.mods.effective(platform), ..binding };
                if action.matches(base, platform, input) {
                    continue;
                }

                if let Some(holder) =
                    Self::all().find(|other| action.competes(*other) && other.matches(merged, platform, input) && !other.matches(draft, platform, input))
                {
                    return Some((holder, input));
                }
            }
        }
        None
    }

    fn displace(self, prefs: &mut Prefs, platform: Platform, input: Pointer) {
        // Navigation competes with commands on every canvas, but never in Explorer
        if Self::NAVIGATION.contains(&self) {
            prefs.pointer_shortcuts.retain(|id, buttons| {
                if !id.starts_with("ui.explorer.") {
                    buttons.retain(|button| !button.matches(input, platform));
                }
                !buttons.is_empty()
            });
        }
        for other in Self::all() {
            if self.competes(other) && other.matches(prefs, platform, input) {
                let mut remaining = other.bindings(prefs).into_owned();
                remaining.retain(|binding| !binding.matches(input, platform));
                prefs.gestures.insert(other, remaining);
            }
        }
    }

    pub(crate) fn reset(self, prefs: &mut Prefs, platform: Platform) {
        prefs.gestures.remove(&self);
        for mut input in self.bindings(prefs).into_owned() {
            input.mods = input.mods.effective(platform);
            self.displace(prefs, platform, input);
        }
    }

    pub(crate) fn assign(self, prefs: &mut Prefs, platform: Platform, slot: usize, next: Option<Pointer>) {
        let mut keys = self.bindings(prefs).into_owned();
        if slot < keys.len() {
            keys.remove(slot);
        }
        if let Some(input) = next {
            self.displace(prefs, platform, input);
            if !keys.iter().any(|key| key.matches(input, platform)) {
                keys.insert(slot.min(keys.len()), input);
            }
        }
        prefs.gestures.insert(self, keys);
    }
}
