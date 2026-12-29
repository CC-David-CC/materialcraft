use craft_automation::ui::agents::AgentsWords;
use craft_ui::runtime::env::Env;
use egui::Ui;
use materialcraft_automation::agents::APP_NAME;
use std::sync::Arc;

pub(crate) struct PageLabels {
    pub(super) words: Arc<AgentsWords>,
    pub(super) closed: String,
}

impl PageLabels {
    pub(crate) fn new(ui: &Ui) -> Self {
        let words = Env::of(ui).words::<AgentsWords>();
        Self { closed: words.when_closed.fill(&[("app", APP_NAME)]), words }
    }
}
