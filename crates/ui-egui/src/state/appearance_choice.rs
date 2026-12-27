use craft_theme::{ComponentSet, ModeChoice, Size, ThemePair};
use serde::{Deserialize, Serialize};

/// The theme, mode and size this app shows, as its settings file stores them. A field left `None` shows the app's
/// default (`appearance::app_defaults`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearanceChoice {
    /// The theme for each mode.
    pub theme: Option<ThemePair>,
    /// Light, dark or the OS's mode.
    pub mode: Option<ModeChoice>,
    /// The size set.
    pub size: Option<Size>,
    /// The component set. Settings files hold this field, and no preference sets it.
    #[serde(default)]
    pub set: Option<ComponentSet>,
}

impl AppearanceChoice {
    /// A choice of theme, mode and size. The component set follows the app's default.
    pub const fn new(theme: Option<ThemePair>, mode: Option<ModeChoice>, size: Option<Size>) -> Self {
        Self { theme, mode, size, set: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys and values of settings files that earlier versions wrote.
    #[test]
    fn a_saved_choice_keeps_its_form() {
        let saved = serde_json::json!({
            "theme": {"light": "craft.pro-light-gray", "dark": "craft.pro"},
            "mode": "light",
            "size": "comfortable",
            "set": null,
        });
        let choice: AppearanceChoice = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!((choice.mode, choice.size), (Some(ModeChoice::Light), Some(Size::Comfortable)));
        assert_eq!(serde_json::to_value(&choice).unwrap(), saved);

        let partial: AppearanceChoice = serde_json::from_value(serde_json::json!({"size": "compact"})).unwrap();
        assert_eq!(partial, AppearanceChoice::new(None, None, Some(Size::Compact)));
    }
}
