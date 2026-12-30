use serde::{Deserialize, Serialize};

use super::place::Place;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ToolbarLayout {
    pub(super) tools: Place,
    pub(super) display: Place,
    pub(super) image: Place,
}

impl Default for ToolbarLayout {
    fn default() -> Self {
        Self { tools: Place::Top, display: Place::Bottom, image: Place::Bottom }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use craft_settings::{Location, OpenOptions, SettingsStore, Source, testing::MemoryFiles};
    use std::{path::PathBuf, sync::Arc};

    #[test]
    fn a_floating_view_toolbar_round_trips_beside_docked_toolbars() {
        let layout = ToolbarLayout { tools: Place::Floating([25.0, 50.0]), display: Place::Top, ..Default::default() };

        let files = Arc::new(MemoryFiles::new());
        let open = || SettingsStore::<crate::UiState>::open_with(OpenOptions::new(Location::Dir(PathBuf::from("/settings"))).files(files.clone()));
        let (mut store, _) = open();
        store.update(|ui| ui.view_toolbars = layout);
        store.flush().unwrap();
        let (reopened, report) = open();

        assert_eq!(report.source, Source::File);
        assert_eq!(reopened.get().view_toolbars, layout);
    }
}
