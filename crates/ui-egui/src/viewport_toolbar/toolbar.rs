use craft_ui::contract::Show as _;
use craft_ui::menu::MenuItem;
use craft_ui::runtime::env::Env;
use egui::Ui;

use super::{place::Place, toolbar_layout::ToolbarLayout};
use crate::i18n::tr;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Toolbar {
    Tools,
    Display,
    Image,
}

impl Toolbar {
    pub(super) fn place(self, layout: &mut ToolbarLayout) -> &mut Place {
        match self {
            Self::Tools => &mut layout.tools,
            Self::Display => &mut layout.display,
            Self::Image => &mut layout.image,
        }
    }

    pub(crate) fn grip(self, ui: &mut Ui, layout: &mut ToolbarLayout) -> bool {
        let label = match self {
            Self::Tools => "Move 3D view tools",
            Self::Display => "Move 3D view display bar",
            Self::Image => "Move 2D view display bar",
        };
        let across = self == Self::Tools && matches!(layout.tools, Place::Left | Place::Right);
        super::grip(ui, label, across, |ui| self.position_rows(ui, layout))
    }

    fn position_rows(self, ui: &mut Ui, layout: &mut ToolbarLayout) {
        let place = self.place(layout);

        for (next, label) in [(Place::Top, "Top"), (Place::Bottom, "Bottom"), (Place::Left, "Left"), (Place::Right, "Right")] {
            if matches!(next, Place::Left | Place::Right) && self != Toolbar::Tools {
                continue;
            }

            if MenuItem::new(tr(label)).radio_mark(*place == next).show(ui).ran {
                *place = next;
            }
        }

        let floating = matches!(place, Place::Floating(_));
        if MenuItem::new(tr("Floating")).radio_mark(floating).show(ui).ran && !floating {
            let inset = Env::of(ui).tokens.size.control.md;
            *place = Place::Floating([inset, inset]);
        }
    }
}
