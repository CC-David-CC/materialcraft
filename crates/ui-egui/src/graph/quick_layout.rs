use crate::i18n::tr;
use craft_ui::contract::Show as _;
use craft_ui::menu::MenuItem;
use serde::{Deserialize, Serialize};

use super::{quick_group::QuickGroup, quick_group_landing::QuickGroupLanding};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct QuickLayout {
    pub(super) order: [QuickGroup; 3],
    // Optional fields can be omitted in TOML, unlike absent elements in an array
    #[serde(skip_serializing_if = "Option::is_none")]
    nodes: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    align: Option<[f32; 2]>,
}

impl Default for QuickLayout {
    fn default() -> Self {
        Self { order: [QuickGroup::Nodes, QuickGroup::Parent, QuickGroup::Align], nodes: None, parent: None, align: None }
    }
}

impl QuickLayout {
    pub(super) fn floating(&self, group: QuickGroup) -> Option<[f32; 2]> {
        match group {
            QuickGroup::Nodes => self.nodes,
            QuickGroup::Parent => self.parent,
            QuickGroup::Align => self.align,
        }
    }

    pub(super) fn positions(&mut self, ui: &mut egui::Ui, group: QuickGroup) {
        let first = self.order.into_iter().find(|&other| other != group);
        if MenuItem::new(tr("Dock at start of row")).show(ui).ran {
            self.land(group, QuickGroupLanding::Dock(first));
        }
        if MenuItem::new(tr("Dock at end of row")).show(ui).ran {
            self.land(group, QuickGroupLanding::Dock(None));
        }
        let floating = self.floating(group).is_some();
        if MenuItem::new(tr("Floating")).radio_mark(floating).show(ui).ran && !floating {
            let inset = craft_ui::runtime::env::Env::of(ui).tokens.size.control.md;
            self.land(group, QuickGroupLanding::Floating([inset, 2.0 * inset]));
        }
    }

    pub(super) fn land(&mut self, group: QuickGroup, landing: QuickGroupLanding) {
        let slot = match group {
            QuickGroup::Nodes => &mut self.nodes,
            QuickGroup::Parent => &mut self.parent,
            QuickGroup::Align => &mut self.align,
        };
        match landing {
            QuickGroupLanding::Floating(at) => *slot = Some(at),
            QuickGroupLanding::Dock(before) => {
                *slot = None;

                // Insert at the marked gap without reordering the other groups
                let mut groups = self.order.into_iter().filter(|&other| other != group);
                let index = before.and_then(|next| groups.clone().position(|other| other == next)).unwrap_or(2);
                self.order = std::array::from_fn(|at| if at == index { group } else { groups.next().unwrap_or(group) });
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use craft_settings::{Location, OpenOptions, SettingsStore, Source, testing::MemoryFiles};
    use std::{path::PathBuf, sync::Arc};

    #[test]
    fn mixed_floating_and_docked_groups_round_trip_through_settings() {
        let mut layout = QuickLayout::default();
        layout.land(QuickGroup::Parent, QuickGroupLanding::Floating([25.0, 50.0]));
        layout.land(QuickGroup::Align, QuickGroupLanding::Dock(Some(QuickGroup::Nodes)));
        let mut function = QuickLayout::default();
        function.land(QuickGroup::Nodes, QuickGroupLanding::Floating([70.0, 90.0]));

        let files = Arc::new(MemoryFiles::new());
        let open = || SettingsStore::<crate::UiState>::open_with(OpenOptions::new(Location::Dir(PathBuf::from("/settings"))).files(files.clone()));
        let (mut store, _) = open();
        store.update(|ui| {
            ui.graph_toolbars = layout;
            ui.function_toolbars = function;
        });
        store.flush().unwrap();
        let (reopened, report) = open();
        assert_eq!(reopened.get().function_toolbars, function);
        let reopened = reopened.get().graph_toolbars;

        assert_eq!(report.source, Source::File);
        assert_eq!(reopened, layout);
        assert_eq!(reopened.floating(QuickGroup::Parent), Some([25.0, 50.0]));
        assert!(reopened.floating(QuickGroup::Nodes).is_none() && reopened.floating(QuickGroup::Align).is_none());
        assert_eq!(reopened.order[0], QuickGroup::Align);
    }
}
