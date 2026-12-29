//! Shared choices for Home and New. Keep recent files within reach on Home
//! and open the complete catalog through the Browse all templates action.

use crate::i18n::tr;
pub(crate) use materialcraft_engine::samples::Starter as TemplateCard;
use materialcraft_engine::samples::starter;

pub(crate) fn cards() -> impl IntoIterator<Item = &'static TemplateCard> {
    ["layered", "layered_direction", "layered_coat", "layered_scatter"].into_iter().filter_map(starter)
}

pub(crate) fn template(card: &TemplateCard) -> craft_ui::shell::Template {
    craft_ui::shell::Template::new(card.id, tr(card.label), tr(card.section)).description(tr(card.description))
}
